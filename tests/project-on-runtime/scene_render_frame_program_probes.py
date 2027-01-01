# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The nodes of the Scene Render frame program tests: one that reports the picture Scene Render
holds steady, a video playing into a camera card, face points arriving each tick, and one that
reports how many of Scene Render's pictures differ."""

import hashlib
import json
import os
import time
import traceback
from typing import Annotated, Callable

import numpy
from tatolab.sdk import (
    ColorInfo,
    InputPin,
    NodeOutputTextureRing,
    OutputPin,
    RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Tensor,
    Texture,
    TexturePixelFormats,
    TextureToWrite,
    log,
    node,
)

#: The marker each steady picture is reported under.
STEADY_PICTURE_MARKER = "SCENE_RENDER_STEADY_PICTURE"
#: How many pictures in a row of one shape must be identical for the picture to be steady.
PICTURES_IN_A_ROW_FOR_A_STEADY_ONE = 8
#: The marker the count of differing pictures is reported under, and how many pictures it counts.
DIFFERING_PICTURES_MARKER = "SCENE_RENDER_DIFFERING_PICTURES"
PICTURES_COUNTED = 120
#: The last pictures counted over which the report counts each picture that differs from the one
#: before it: past where a single frame landing once could change them more than once.
PICTURES_OF_THE_FINAL_STRETCH = 20
#: The size of the video played into the camera card, and the colors it cycles through, a
#: frame each.
VIDEO_WIDTH = 64
VIDEO_HEIGHT = 36
VIDEO_COLORS = ((230, 40, 40, 255), (40, 230, 40, 255), (40, 40, 230, 255))
#: How long a picture is waited for: lavapipe compiles kernels as the first frame runs them, for
#: longer than the engine waits on one read.
A_PICTURE_IS_DRAWN_WITHIN_SECONDS = 60.0


def pixels_once_drawn(frame: Texture) -> numpy.ndarray:
    """A copy of the pixels of `frame`, read again each time the engine's wait for the GPU to draw
    it runs out, for `A_PICTURE_IS_DRAWN_WITHIN_SECONDS` at most."""
    deadline = time.monotonic() + A_PICTURE_IS_DRAWN_WITHIN_SECONDS
    while True:
        try:
            with frame.cpu() as pixels:
                return numpy.array(pixels, order="C")
        except RuntimeError as refusal:
            if "timed out after" not in str(refusal) or time.monotonic() >= deadline:
                raise


@node(execution="reactive")
def ReportsEachSteadyPicture(
    *,
    picture: InputPin[Annotated[Texture, StreamDelivery("newest")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Hashes each picture it receives and reports its shape and hash each time
    `PICTURES_IN_A_ROW_FOR_A_STEADY_ONE` more pictures in a row are identical. The fully
    transparent pictures the runtime sends in Scene Render's place until the scene arrives are
    left out."""
    newest: "tuple[tuple[int, ...], str] | None" = None
    in_a_row = 0
    failed = False

    def report(observation: dict) -> None:
        log.info(f"MARKER:{STEADY_PICTURE_MARKER} " + json.dumps({"pid": os.getpid(), **observation}))

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal failed, newest, in_a_row
        frame = picture.read()
        if frame is None or failed:
            return
        try:
            held = pixels_once_drawn(frame)
            if not held.any():
                return
            seen = (tuple(held.shape), hashlib.sha256(held.tobytes()).hexdigest())
        except BaseException:  # noqa: BLE001 — reported for the asserting test
            failed = True
            report({"failure": traceback.format_exc()})
            return
        in_a_row = in_a_row + 1 if seen == newest else 1
        newest = seen
        if in_a_row % PICTURES_IN_A_ROW_FOR_A_STEADY_ONE == 0:
            shape, sha256 = seen
            report({"shape": list(shape), "sha256": sha256})

    return each_frame


@node(execution="continuous", interval_ms=16)
def PlaysAVideo(
    *,
    video: OutputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm")]],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Writes a new frame of its video each tick, from its own output pool, each a flat color
    of `VIDEO_COLORS` in turn."""
    ring = NodeOutputTextureRing("rgba8_unorm", ["texture_binding"])
    gpu = ctx.gpu_full_access
    played = 0

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal played
        texture = ring.next_texture_for_this_frame(gpu, VIDEO_WIDTH, VIDEO_HEIGHT)
        texture.lock(read_only=False)
        try:
            texture.as_numpy()[...] = VIDEO_COLORS[played % len(VIDEO_COLORS)]
        finally:
            texture.unlock()
        played += 1
        video.write(TextureToWrite.of_texture(texture, ColorInfo()), timestamp_ns=frame_ctx.time)

    return each_frame


@node(execution="reactive")
def ReportsHowManyPicturesDiffer(
    *,
    picture: InputPin[Annotated[Texture, StreamDelivery("newest")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Hashes the first `PICTURES_COUNTED` pictures it receives and reports how many distinct
    ones they were, all of them and the later half's, and how many of the last
    `PICTURES_OF_THE_FINAL_STRETCH` differ from the picture before each. The fully transparent
    pictures the runtime sends in Scene Render's place until the scene arrives are left out."""
    hashes: "list[str]" = []
    done = False

    def report(observation: dict) -> None:
        log.info(f"MARKER:{DIFFERING_PICTURES_MARKER} " + json.dumps({"pid": os.getpid(), **observation}))

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal done
        del frame_ctx
        frame = picture.read()
        if frame is None or done:
            return
        try:
            held = pixels_once_drawn(frame)
            if not held.any():
                return
            hashes.append(hashlib.sha256(held.tobytes()).hexdigest())
        except BaseException:  # noqa: BLE001 — reported for the asserting test
            done = True
            report({"failure": traceback.format_exc()})
            return
        if len(hashes) >= PICTURES_COUNTED:
            done = True
            report(
                {
                    "pictures": len(hashes),
                    "distinct": len(set(hashes)),
                    # Past the start, where the scene drawn before the first video frame is one.
                    "distinct_in_the_later_half": len(set(hashes[PICTURES_COUNTED // 2 :])),
                    "changes_in_the_final_stretch": changes_among(
                        hashes[PICTURES_COUNTED - PICTURES_OF_THE_FINAL_STRETCH - 1 :]
                    ),
                }
            )

    return each_frame


def changes_among(hashes: "list[str]") -> int:
    """How many of `hashes`, past the first, differ from the one before."""
    return sum(1 for before, after in zip(hashes, hashes[1:]) if before != after)


#: The face points written each tick: as many as Face landmarks writes, three numbers each.
FACE_POINT_COUNT = 478


@node(execution="continuous", interval_ms=16)
def WritesFacePoints(
    *,
    face_points: OutputPin[Tensor],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Writes new face points each tick, as Face landmarks writes them: a GPU tensor named
    `points`, float32 [478, 3], from its own output pool."""
    gpu = ctx.gpu_full_access

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        del frame_ctx
        with gpu.acquire_storage_buffer_from_node_output_pool(
            "face-points", 3, [FACE_POINT_COUNT, 3], "float32"
        ) as points:
            # A Tensor write takes a mapping of name to tensor surface, which the pin's typed
            # overloads do not state.
            face_points.write({"points": points})  # pyright: ignore[reportArgumentType]

    return each_frame
