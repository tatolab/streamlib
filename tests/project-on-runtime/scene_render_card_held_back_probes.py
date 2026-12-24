# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The nodes of the held-back camera card test: a video on an interval of its own, one frame of
which keeps the GPU busy long after it is written, with the mask found in that frame; and one that
reports the video color the card shows each time it changes."""

import json
import os
import struct
import time
import traceback
from typing import Annotated, Any, Callable

import numpy
from tatolab.sdk import (
    ColorInfo,
    Input,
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

#: The marker the video reports under once its last frame is written, and the marker each color the card
#: turns to is reported under.
HELD_FRAME_MARKER = "SCENE_RENDER_CARD_HELD_FRAME"
CARD_COLOR_MARKER = "SCENE_RENDER_CARD_COLOR"

VIDEO_WIDTH, VIDEO_HEIGHT = 64, 36
#: The color of the video's frames before the held one, of that one, and of the frames after it:
#: colors nothing else in the stand-in scene has.
VIDEO_COLORS = {"before": (230, 40, 230), "held": (40, 230, 40), "after": (230, 230, 40)}
#: How far each channel of a drawn pixel may be from the video's for the card to be showing it,
#: and how many such pixels the card fills at least.
CHANNEL_TOLERANCE = 24
PIXELS_THE_CARD_FILLS = 1000

#: The video's interval, about half a frame of a 60 Hz beat, so each tick of the beat finds a new
#: frame.
VIDEO_INTERVAL_MS = 8
#: How long the held frame keeps the GPU: several ticks of the beat, and short enough that the
#: desktop drawn by the same GPU only skips a few frames.
HELD_MS = 80.0
#: The steps measured first, and the GPU time long enough to reckon the held frame's from.
FIRST_STEPS_MEASURED = 1 << 14
MEASURED_MS_TO_RECKON_FROM = 4.0
#: How many frames of so many steps are measured.
FRAMES_MEASURED = 3
#: The most steps a frame may take, whatever was measured.
MOST_STEPS = 1 << 23
#: The frames written between the measuring and the held one, and after the held one: fewer than
#: the video frames Scene Render holds, so it still holds the held one.
FRAMES_BEFORE_THE_HELD_ONE = 40
FRAMES_AFTER_THE_HELD_ONE = 3
#: How long the video waits past the held frame before the next: longer than Scene Render takes to
#: draw it.
SETTLE_SECONDS = 0.4

FULL_SCREEN_TRIANGLE_VERTEX = """
float4 main(uint corner : SV_VulkanVertexID) : SV_Position {
    float2 at = float2(float((corner << 1u) & 2u), float(corner & 2u));
    return float4(at * 2.0 - 1.0, 0.0, 1.0);
}
"""

#: Paints a color after as many steps as it is told, each needing the one before. The steps never
#: reach zero, which the compiler cannot know, so it leaves none out.
PAINT_AFTER_STEPS_FRAGMENT = """
struct Paint { float4 color; uint4 steps; };
[[vk::push_constant]] ConstantBuffer<Paint> paint;
float4 main(float4 position : SV_Position) : SV_Target0 {
    uint state = uint(position.x) * 4099u + uint(position.y) * 65537u + 1u;
    for (uint step = 0u; step < paint.steps.x; step++) {
        state ^= state << 13u;
        state ^= state >> 17u;
        state ^= state << 5u;
    }
    return state == 0u ? float4(0.0, 0.0, 0.0, 0.0) : paint.color;
}
"""


def paint_bytes(color: "tuple[int, int, int]", steps: int) -> bytes:
    return struct.pack("<4f4I", *(channel / 255 for channel in color), 1.0, steps, 0, 0, 0)


@node(execution="continuous", interval_ms=VIDEO_INTERVAL_MS)
def PlaysAVideoWithOneFrameHeldBack(
    *,
    hold_a_frame: Input[bool] = Input(False),
    write_the_mask: Input[bool] = Input(False),
    video: OutputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm")]],
    mask: OutputPin[Annotated[Texture, TexturePixelFormats("r8_unorm")]],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Writes a frame of the color `before` each tick. Once `hold_a_frame` is set, writes one of
    the color `held` that the GPU finishes about `HELD_MS` later, then a few of the color `after`,
    and reports how long the GPU held that frame. Once `write_the_mask` is set too, writes a mask
    that shows everything, found in the held frame, and nothing more."""
    gpu = ctx.gpu_full_access
    usage = ["render_attachment", "texture_binding", "copy_src", "copy_dst"]
    kernel = gpu.create_graphics_kernel(
        color_attachment_formats=["rgba8_unorm"],
        vertex_source=FULL_SCREEN_TRIANGLE_VERTEX,
        fragment_source=PAINT_AFTER_STEPS_FRAGMENT,
        push_constant_size=32,
        label="paint-after-steps",
    )
    painted = gpu.acquire_texture(VIDEO_WIDTH, VIDEO_HEIGHT, "rgba8_unorm", usage)
    video_ring = NodeOutputTextureRing("rgba8_unorm", usage)
    mask_ring = NodeOutputTextureRing("r8_unorm", ["texture_binding"])
    program = gpu.frame_program("paint-after-steps")
    with program.declare() as declaration:
        paint = declaration.per_frame_bytes("paint", paint_bytes(VIDEO_COLORS["before"], 0))
        exported = declaration.export(video_ring, VIDEO_WIDTH, VIDEO_HEIGHT)
        declaration.draw(
            kernel,
            bindings={},
            color_targets=[painted],
            extent=(VIDEO_WIDTH, VIDEO_HEIGHT),
            vertex_count=3,
            push_constants=paint,
            name="paint",
        )
        declaration.copy(painted, exported, name="export")
    held_steps = 0
    frames_since_asked = 0
    held_timestamp_ns = 0
    held_ms = 0.0
    done = False

    def draw(color: str, steps: int = 0) -> Any:
        with program.frame() as frame:
            frame.set(paint, paint_bytes(VIDEO_COLORS[color], steps))
        return frame

    def write_the_frame_drawn(timestamp_ns: int) -> None:
        video.write(TextureToWrite.of_texture(program.exported(video_ring), ColorInfo()), timestamp_ns=timestamp_ns)

    def ms_until_the_gpu_painted_it(since: float) -> float:
        """A pixel is read, since a lock by itself waits for nothing the GPU does."""
        painted.lock(read_only=True)
        try:
            painted.as_numpy()[0, 0].tolist()
        finally:
            painted.unlock()
        return (time.monotonic() - since) * 1000.0

    def shortest_gpu_ms_of(steps: int) -> float:
        """The least time the GPU spent painting a few frames of so many steps, which leaves out
        what it did for others before it came to one. Each time arrives with a later frame's
        answer."""
        measured: "set[int]" = set()
        gpu_ms: "list[float]" = []
        while len(gpu_ms) < FRAMES_MEASURED:
            frame = draw("before", steps)
            gpu_ms += [
                milliseconds
                for completed in frame.gpu_times_of_completed_ticks
                if completed.tick in measured
                for name, milliseconds in completed.gpu_time_of_each_pass
                if name == "paint"
            ]
            measured.add(frame.tick)
            ms_until_the_gpu_painted_it(time.monotonic())
        return min(gpu_ms)

    def steps_that_take_the_held_time() -> int:
        """Doubled from a few until they take long enough to reckon from."""
        steps = FIRST_STEPS_MEASURED
        while (measured_ms := shortest_gpu_ms_of(steps)) < MEASURED_MS_TO_RECKON_FROM and steps < MOST_STEPS:
            steps *= 2
        return min(int(steps * HELD_MS / measured_ms), MOST_STEPS)

    def report(observation: dict) -> None:
        log.info(f"MARKER:{HELD_FRAME_MARKER} " + json.dumps({"pid": os.getpid(), **observation}))

    def play(now_ns: int) -> None:
        nonlocal held_steps, frames_since_asked, held_timestamp_ns, held_ms, done
        if not hold_a_frame.get():
            draw("before")
            write_the_frame_drawn(now_ns)
            return
        if held_steps == 0:
            held_steps = steps_that_take_the_held_time()
            return
        # Counted once written: a frame dropped at the budget raises, and the next tick draws it.
        if frames_since_asked < FRAMES_BEFORE_THE_HELD_ONE:
            draw("before")
            write_the_frame_drawn(now_ns)
        elif frames_since_asked == FRAMES_BEFORE_THE_HELD_ONE:
            draw("held", held_steps)
            write_the_frame_drawn(now_ns)
            held_timestamp_ns = now_ns
            held_ms = ms_until_the_gpu_painted_it(time.monotonic())
            time.sleep(SETTLE_SECONDS)
        elif frames_since_asked <= FRAMES_BEFORE_THE_HELD_ONE + FRAMES_AFTER_THE_HELD_ONE:
            draw("after")
            write_the_frame_drawn(now_ns)
            if frames_since_asked == FRAMES_BEFORE_THE_HELD_ONE + FRAMES_AFTER_THE_HELD_ONE:
                report({"held_ms_past_its_write": held_ms, "steps": held_steps})
        elif write_the_mask.get():
            everything = mask_ring.next_texture_for_this_frame(gpu, VIDEO_WIDTH, VIDEO_HEIGHT)
            everything.lock(read_only=False)
            try:
                everything.as_numpy()[...] = 255
            finally:
                everything.unlock()
            mask.write(TextureToWrite.of_texture(everything, ColorInfo()), timestamp_ns=held_timestamp_ns)
            done = True
        frames_since_asked += 1

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal done
        if done:
            return
        try:
            play(frame_ctx.time)
        except Exception:  # noqa: BLE001 — reported for the asserting test
            done = True
            report({"failure": traceback.format_exc()})

    return each_frame


@node(execution="reactive")
def ReportsEachColorTheCardTurnsTo(
    *,
    picture: InputPin[Annotated[Texture, StreamDelivery("newest")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Reports which of `VIDEO_COLORS` the card shows, by name, each time that changes."""
    shown: "str | None" = None

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal shown
        del frame_ctx
        frame = picture.read()
        if frame is None:
            return
        with frame.cpu() as pixels:
            held = numpy.asarray(pixels)[..., :3].astype(numpy.int16)
            pixels_of = {
                name: int((numpy.abs(held - numpy.array(color)) <= CHANNEL_TOLERANCE).all(axis=-1).sum())
                for name, color in VIDEO_COLORS.items()
            }
        color, pixel_count = max(pixels_of.items(), key=lambda each: each[1])
        if pixel_count >= PIXELS_THE_CARD_FILLS and color != shown:
            shown = color
            log.info(f"MARKER:{CARD_COLOR_MARKER} " + json.dumps({"color": color, "pixels": pixel_count}))

    return each_frame
