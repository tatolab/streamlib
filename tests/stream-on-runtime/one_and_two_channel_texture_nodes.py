# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The writer and the reader `test_one_and_two_channel_textures.py` wires: a Python node that
writes an `r32_float` texture of its own and the tensors `TensorToTexture` turns into an
`r32_float` and an `rg16_float` texture, and a node that reads the values of each back.

In its own module because a helper process imports each class by its import path, and a class
declared inside a pytest module would have the child import the test suite.
"""

import json
from typing import Annotated, Callable

import numpy

from tatolab.stream import (
    ColorInfo,
    InputPin,
    NodeOutputTextureRing,
    OutputPin,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Tensor,
    Texture,
    TexturePixelFormats,
    TextureToWrite,
    log,
    node,
)

PICTURE_WIDTH = 64
PICTURE_HEIGHT = 32

#: How many frames of each texture the reader reads before it reports.
FRAMES_TO_READ = 20


def one_channel_values() -> numpy.ndarray:
    """A `[h, w]` float32 ramp, each pixel a value of its own."""
    return (
        numpy.arange(PICTURE_WIDTH * PICTURE_HEIGHT, dtype=numpy.float32).reshape(
            PICTURE_HEIGHT, PICTURE_WIDTH
        )
        * 0.5
        - 100.0
    )


def two_channel_values() -> numpy.ndarray:
    """A `[h, w, 2]` float16 ramp, each channel value exact in float16."""
    channel_values = numpy.arange(PICTURE_WIDTH * PICTURE_HEIGHT * 2) % 1024
    return (channel_values * 0.25).astype(numpy.float16).reshape(
        PICTURE_HEIGHT, PICTURE_WIDTH, 2
    )


@node(execution="continuous", interval_ms=20)
def WritesOneAndTwoChannelValues(
    *,
    depth: OutputPin[Annotated[Texture, TexturePixelFormats("r32_float")]],
    depth_tensor: OutputPin[Tensor],
    flow_tensor: OutputPin[Tensor],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Writes `one_channel_values` into an `r32_float` texture of its own ring on `depth`, and
    as a `[h, w, 1]` float32 tensor on `depth_tensor`; writes `two_channel_values` as a
    `[h, w, 2]` float16 tensor on `flow_tensor`. Each tick."""

    ring = NodeOutputTextureRing("r32_float", ["texture_binding"], depth=2)

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        slot = ring.next_texture_for_this_frame(
            ctx.gpu_limited_access, PICTURE_WIDTH, PICTURE_HEIGHT
        )
        slot.lock(read_only=False)
        try:
            slot.as_numpy()[:] = one_channel_values()
        finally:
            slot.unlock()
        depth.write(TextureToWrite.of_texture(slot, ColorInfo()))
        depth_tensor.write(
            {"image": numpy.ascontiguousarray(one_channel_values()[:, :, None])}
        )
        flow_tensor.write({"image": numpy.ascontiguousarray(two_channel_values())})

    return each_frame


@node(execution="reactive")
def ReportsTheValuesOfEachTexture(
    *,
    from_python: InputPin[
        Annotated[Texture, TexturePixelFormats("r32_float"), StreamDelivery("newest")]
    ],
    from_rust: InputPin[
        Annotated[Texture, TexturePixelFormats("r32_float"), StreamDelivery("newest")]
    ],
    from_rust_two_channel: InputPin[
        Annotated[Texture, TexturePixelFormats("rg16_float"), StreamDelivery("newest")]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Reads the values of each texture it is sent and reports, once it has read
    `FRAMES_TO_READ` of each, what it read."""

    expected = {
        "from_python": one_channel_values(),
        "from_rust": one_channel_values(),
        "from_rust_two_channel": two_channel_values(),
    }
    pins = {
        "from_python": from_python,
        "from_rust": from_rust,
        "from_rust_two_channel": from_rust_two_channel,
    }
    read = {name: {"frames_read": 0, "frames_differing": 0, "failures": []} for name in pins}
    reported = False

    def read_one(ctx: RuntimeContextLimitedAccess, name: str) -> None:
        texture = pins[name].read()
        if texture is None:
            return
        tally = read[name]
        tally["frames_read"] += 1
        tally["format"] = texture.format
        try:
            with ctx.gpu_limited_access.resolve_surface(texture.surface_id) as surface:
                surface.lock()
                values = surface.as_numpy().copy()
                surface.unlock()
            tally["shape"] = list(values.shape)
            tally["dtype"] = str(values.dtype)
            if values.shape != expected[name].shape or not numpy.array_equal(
                values, expected[name]
            ):
                tally["frames_differing"] += 1
        except Exception as failure:  # noqa: BLE001 — a texture that cannot be read differs
            tally["frames_differing"] += 1
            if len(tally["failures"]) < 3:
                tally["failures"].append(str(failure))

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal reported
        if reported:
            return
        for name in pins:
            read_one(ctx, name)
        if all(tally["frames_read"] >= FRAMES_TO_READ for tally in read.values()):
            reported = True
            log.info("MARKER:ONE_AND_TWO_CHANNEL_VALUES_READ " + json.dumps(read))

    return each_frame
