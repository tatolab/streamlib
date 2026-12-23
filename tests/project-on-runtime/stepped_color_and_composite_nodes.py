# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The nodes of the stepped color and composite picture test: a source of light and a slower mask
whose pictures repeat in a cycle, and a node that hashes each picture of one cycle.

A transform's kernel is built off the frame, so the first picture it hands on differs from run to
run. Each picture's timestamp says its place in the cycle, so a whole cycle hashed is the same
pictures whichever came first.
"""

import hashlib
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

LIGHT_FORMAT = "rgba16_float"
MASK_FORMAT = "rgba8_unorm"
WIDTH = 64
HEIGHT = 36
MASK_SIDE = 20
#: The step of the project's clock, and the interval the source writes at.
STEP_MS = 16
#: How many pictures the source writes before its light repeats.
PICTURES_IN_A_CYCLE = 32
#: The source writes its mask with one picture in this many: 15 a second to the light's 60.
PICTURES_FOR_EACH_MASK = 4
#: The timestamp of the source's first picture, past any the runtime stamps on a transparent
#: picture it sends in a node's place until the node is ready.
FIRST_PICTURE_TIMESTAMP_NS = 4_000_000_000_000_000_000


def light_of(place_in_the_cycle: int) -> numpy.ndarray:
    """Premultiplied light past 1.0, its columns moved by its place in the cycle."""
    y, x = numpy.mgrid[0:HEIGHT, 0:WIDTH].astype(numpy.float32)
    alpha = 0.25 + 0.75 * y / (HEIGHT - 1)
    straight = numpy.stack([4.0 * x / (WIDTH - 1), 1.5 * y / (HEIGHT - 1), 0.02 + x * y / (WIDTH * HEIGHT)], axis=-1)
    picture = numpy.concatenate([straight * alpha[..., None], alpha[..., None]], axis=-1)
    return numpy.roll(picture, 2 * place_in_the_cycle, axis=1).astype(numpy.float16)


def mask_of(mask_in_the_cycle: int) -> numpy.ndarray:
    """A premultiplied white ramp, its rows moved by its place among the cycle's masks."""
    y, x = numpy.mgrid[0:MASK_SIDE, 0:MASK_SIDE]
    covered = ((x * 9 + y * 4) % 256).astype(numpy.uint8)
    return numpy.roll(numpy.repeat(covered[..., None], 4, axis=-1), 2 * mask_in_the_cycle, axis=0)


@node.meta(description="Writes light that repeats in a cycle, and a mask with one picture in four.")
@node(execution="continuous", interval_ms=STEP_MS)
def LightAndItsSlowerMask(
    *,
    light: OutputPin[Annotated[Texture, TexturePixelFormats(LIGHT_FORMAT)]],
    mask: OutputPin[Annotated[Texture, TexturePixelFormats(MASK_FORMAT)]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Each mask is written before the light of its step, so whatever reads both has the mask by
    the time that light, or anything made from it, arrives."""
    light_ring = NodeOutputTextureRing(LIGHT_FORMAT, ["texture_binding"])
    mask_ring = NodeOutputTextureRing(MASK_FORMAT, ["texture_binding"])
    pictures_written = 0

    def written_into_a_slot(ctx: RuntimeContextLimitedAccess, ring: NodeOutputTextureRing, pixels: numpy.ndarray):
        height, width = pixels.shape[:2]
        slot = ring.next_texture_for_this_frame(ctx.gpu_limited_access, width, height)
        slot.lock(read_only=False)
        try:
            slot.as_numpy()[:height, :width] = pixels
        finally:
            slot.unlock()
        return slot

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal pictures_written
        place = pictures_written % PICTURES_IN_A_CYCLE
        timestamp_ns = FIRST_PICTURE_TIMESTAMP_NS + pictures_written
        if place % PICTURES_FOR_EACH_MASK == 0:
            slot = written_into_a_slot(ctx, mask_ring, mask_of(place // PICTURES_FOR_EACH_MASK))
            mask.write(TextureToWrite.of_texture(slot, ColorInfo()), timestamp_ns=timestamp_ns)
        slot = written_into_a_slot(ctx, light_ring, light_of(place))
        light.write(
            TextureToWrite.of_texture(slot, ColorInfo(space="Linear Rec.709 (sRGB)")), timestamp_ns=timestamp_ns
        )
        pictures_written += 1

    return each_frame


@node.meta(description="Reports the hash of each picture of one cycle, by its place in the cycle.")
@node(execution="reactive")
def HashesOneCycle(
    *,
    picture: InputPin[Annotated[Texture, StreamDelivery("ordered")]],
    marker: Input[str] = Input(""),
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Reports once under `marker`, when a picture of every place in the cycle was hashed."""
    hash_by_place: "dict[int, str]" = {}
    reported = False

    def report(observation: "dict[str, object]") -> None:
        nonlocal reported
        reported = True
        log.info(f"MARKER:{marker.get()} " + json.dumps(observation))

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        del ctx
        frame = picture.read()
        if frame is None or reported or frame.timestamp_ns < FIRST_PICTURE_TIMESTAMP_NS:
            return
        try:
            with frame.cpu() as pixels:
                held = numpy.ascontiguousarray(pixels)
                shaped = f"{held.dtype} {held.shape} ".encode()
                place = (frame.timestamp_ns - FIRST_PICTURE_TIMESTAMP_NS) % PICTURES_IN_A_CYCLE
                hash_by_place.setdefault(place, hashlib.sha256(shaped + held.tobytes()).hexdigest())
        except BaseException:  # noqa: BLE001 — reported for the asserting test
            report({"failure": traceback.format_exc()})
            return
        if len(hash_by_place) == PICTURES_IN_A_CYCLE:
            report({"sha256_by_place": [hash_by_place[place] for place in range(PICTURES_IN_A_CYCLE)]})

    return each_frame
