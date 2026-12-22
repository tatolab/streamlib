# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""TAT-1166 experiment: still mask and depth textures standing in for a model, and a saver of one picture."""

from __future__ import annotations

import os
from collections.abc import Callable
from typing import Annotated, Any

import numpy
from tatolab.sdk import (
    ColorInfo, Description, Input, InputPin, Label, NodeOutputTextureRing, OutputPin,
    RuntimeContextFullAccess, RuntimeContextLimitedAccess, StreamDelivery, Texture,
    TexturePixelFormats, TextureToWrite, log, node,
)

USAGE = ["storage_binding", "texture_binding"]


def _still(texture_format: str, load: Callable[[], Any], video: Any, output: Any) -> Callable[[RuntimeContextLimitedAccess], None]:
    ring = NodeOutputTextureRing(texture_format, USAGE)
    filled: "set[str]" = set()
    image: Any = None

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        frame = video.read()
        if frame is None:
            return
        nonlocal image
        if image is None:
            image = load()
        height, width = image.shape
        texture = ring.next_texture_for_this_frame(ctx.gpu_limited_access, width, height)
        slot = texture.surface_id.split("#")[0]
        if slot not in filled:
            texture.lock(read_only=False)
            try:
                pixels = texture.as_numpy()
                pixels[...] = image.reshape(pixels.shape)
            finally:
                texture.unlock()
            filled.add(slot)
            log.info(f"TAT-1166 still {texture_format}: slot {slot} filled, {len(filled)} in all")
        output.write(TextureToWrite.of_texture(texture, ColorInfo()), timestamp_ns=frame.timestamp_ns)

    return each_frame


@node(execution="reactive")
def StillMask(
    *,
    video: InputPin[Annotated[Texture, StreamDelivery("newest"), Description("Frames to keep time with"), Label("Video")]],
    image_path: Input[Annotated[str, Description("A saved array"), Label("Image")]] = Input(""),
    image: OutputPin[Annotated[Texture, TexturePixelFormats("r8_unorm"), Description("The still mask"), Label("Image")]],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    def load() -> Any:
        mask = numpy.load(image_path.get())
        return mask if mask.dtype == numpy.uint8 else (mask.clip(0.0, 1.0) * 255.0).round().astype(numpy.uint8)

    return _still("r8_unorm", load, video, image)


@node(execution="reactive")
def StillDepth(
    *,
    video: InputPin[Annotated[Texture, StreamDelivery("newest"), Description("Frames to keep time with"), Label("Video")]],
    image_path: Input[Annotated[str, Description("A saved array"), Label("Image")]] = Input(""),
    image: OutputPin[Annotated[Texture, TexturePixelFormats("r32_float"), Description("The still depth"), Label("Image")]],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    return _still("r32_float", lambda: numpy.load(image_path.get()).astype(numpy.float32), video, image)


@node(execution="reactive")
def SavesOnePicture(
    *,
    picture: InputPin[Annotated[Texture, StreamDelivery("newest"), Description("Pictures"), Label("Picture")]],
    trigger: Input[Annotated[str, Description("The file whose appearance asks for a picture; it holds where to save it"), Label("Trigger")]] = Input(""),
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    saved = ""

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal saved
        frame = picture.read()
        if frame is None or not os.path.exists(trigger.get()):
            return
        with open(trigger.get()) as file:
            wanted = file.read().strip()
        if not wanted or wanted == saved:
            return
        with frame.cpu() as pixels:
            numpy.save(wanted, numpy.ascontiguousarray(pixels))
        saved = wanted
        log.info(f"TAT-1166 picture saved to {wanted}")

    return each_frame
