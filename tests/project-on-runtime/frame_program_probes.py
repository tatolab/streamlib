# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Probes for retained frame programs, each in a node interpreter of its own.

A program is declared once over the node's socket and runs each frame from a delta in shared
memory. Each probe reports one `MARKER:PROBE_RESULT` JSON line: what the engine answered, the
bytes it had read from the node's socket when it answered, and the pixels the frames drew, read
back on the CPU once every frame counted has run.
"""

import json
import os
import struct
import time
import traceback
from typing import Callable

from tatolab.sdk import (
    GpuContextFullAccess,
    NodeOutputTextureRing,
    RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
    log,
    node,
)

RESULT_MARKER = "MARKER:PROBE_RESULT "
TARGET_SIDE = 64
TARGET_FORMAT = "rgba8_unorm"
TARGET_USAGE = ["render_attachment", "texture_binding", "copy_src", "copy_dst"]
FRAMES_COUNTED = 100
#: How long the node waits after its last counted frame before the frame that reads the count
#: again, so a frame written to the socket meanwhile has been read by the engine.
SETTLE_SECONDS = 0.5
#: The longest the node runs further frames for the GPU times of every frame counted to arrive.
DRAIN_DEADLINE_SECONDS = 20.0

FULL_SCREEN_TRIANGLE_VERTEX = """
float4 main(uint corner : SV_VulkanVertexID) : SV_Position {
    float2 at = float2(float((corner << 1u) & 2u), float(corner & 2u));
    return float4(at * 2.0 - 1.0, 0.0, 1.0);
}
"""

PAINT_PUSHED_COLOR_FRAGMENT = """
struct Paint { float4 color; };
[[vk::push_constant]] ConstantBuffer<Paint> paint;
float4 main(float4 position : SV_Position) : SV_Target0 {
    return paint.color;
}
"""

#: A uniform buffer of 20 KiB, past the 16 KiB arena of a frame program's delta.
PAINT_FROM_A_LARGE_UNIFORM_FRAGMENT = """
struct Large { float4 colors[1280]; };
[[vk::binding(0, 0)]] ConstantBuffer<Large> large;
float4 main(float4 position : SV_Position) : SV_Target0 {
    return large.colors[0];
}
"""
LARGE_UNIFORM_BYTES = 1280 * 16

BLACK = (0.0, 0.0, 0.0, 1.0)


def _report(probe_body: Callable[[], dict]) -> None:
    """One result line per probe; a failure carries its traceback."""
    try:
        observation = probe_body()
    except BaseException:  # noqa: BLE001 — re-raised by the asserting test
        observation = {"failure": traceback.format_exc()}
    log.info(RESULT_MARKER + json.dumps({"pid": os.getpid(), **observation}))


def _color_bytes(color: "tuple[float, float, float, float]") -> bytes:
    return struct.pack("<4f", *color)


def _paint_kernel(gpu: GpuContextFullAccess):
    return gpu.create_graphics_kernel(
        color_attachment_formats=[TARGET_FORMAT],
        vertex_source=FULL_SCREEN_TRIANGLE_VERTEX,
        fragment_source=PAINT_PUSHED_COLOR_FRAGMENT,
        push_constant_size=16,
        label="frame-program-paint",
    )


def _pixels_of(texture) -> "list[list[list[int]]]":
    """Every pixel of `texture`, read on the CPU."""
    texture.lock(read_only=True)
    try:
        return texture.as_numpy().tolist()
    finally:
        texture.unlock()


def _region_of(pixels: "list[list[list[int]]]", width: int, height: int) -> dict:
    """The distinct colors inside the top-left `width` by `height` and outside it."""
    inside, outside = set(), set()
    for row, line in enumerate(pixels):
        for column, pixel in enumerate(line):
            (inside if row < height and column < width else outside).add(tuple(pixel))
    return {"inside": sorted(inside), "outside": sorted(outside)}


def _was_dropped(raised: BaseException) -> bool:
    return type(raised).__name__ == "FrameDroppedAtTheFramesInFlightBudget"


def _frame_color(frame_index: int) -> "tuple[float, float, float, float]":
    """Red, green and blue in turn, so each frame draws another color than the frame before."""
    return [(1.0, 0.0, 0.0, 1.0), (0.0, 1.0, 0.0, 1.0), (0.0, 0.0, 1.0, 1.0)][frame_index % 3]


@node.meta(description="Runs a hundred frames of a retained program, sending nothing on its socket")
@node(execution="continuous", interval_ms=1)
def HundredFramesOfAProgramProbe(
    *, ctx: RuntimeContextFullAccess
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Declares a program drawing a per-frame color into a texture it holds and copying it into a
    texture it exports, then runs frames until a hundred have run, each reading back the bytes the
    engine had read from its socket. Frames dropped at the frames-in-flight budget are counted and
    run again. Once the hundredth has run and a while has passed, one more frame reads the count a
    last time. It then runs further frames, drawing the same color, until the GPU times of every
    tick of the frames counted have arrived, or a deadline passes, and reads the drawn and the
    exported pixels on the CPU."""
    gpu = ctx.gpu_full_access
    kernel = _paint_kernel(gpu)
    target = gpu.acquire_texture(TARGET_SIDE, TARGET_SIDE, TARGET_FORMAT, TARGET_USAGE)
    ring = NodeOutputTextureRing(TARGET_FORMAT, TARGET_USAGE)
    program = gpu.frame_program("hundred-frames")
    with program.declare() as declaration:
        color = declaration.per_frame_bytes("color", _color_bytes(BLACK))
        exported = declaration.export(ring, TARGET_SIDE, TARGET_SIDE)
        declaration.draw(
            kernel,
            bindings={},
            color_targets=[target],
            extent=(TARGET_SIDE, TARGET_SIDE),
            vertex_count=3,
            push_constants=color,
            name="paint",
        )
        declaration.copy(target, exported, name="export")
    #: The frames counted: the hundred, and the one after the settle.
    ran: "list[dict]" = []
    #: Every GPU time any frame carried, as `[carrying tick, its tick, its passes' names]`.
    gpu_times_carried: "list[list]" = []
    dropped = 0
    draining_since: "float | None" = None
    drain_frames = 0
    reported = False

    def ticks_counted() -> "set[int]":
        return {entry["tick"] for entry in ran}

    def ticks_whose_times_arrived() -> "set[int]":
        return {times_tick for _, times_tick, _ in gpu_times_carried}

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal dropped, reported, draining_since, drain_frames
        del frame_ctx
        if reported:
            return
        counting = len(ran) <= FRAMES_COUNTED
        try:
            if len(ran) == FRAMES_COUNTED:
                time.sleep(SETTLE_SECONDS)
            with program.frame() as frame:
                frame.set(color, _color_bytes(_frame_color(min(len(ran), FRAMES_COUNTED))))
            for times in frame.gpu_times_of_completed_ticks:
                gpu_times_carried.append(
                    [frame.tick, times.tick, [name for name, _ in times.gpu_time_of_each_pass]]
                )
            if counting:
                ran.append({"tick": frame.tick, "bytes": frame.bytes_the_engine_read_from_this_helper})
            else:
                drain_frames += 1
        except BaseException as raised:  # noqa: BLE001 — a drop is counted, anything else reported
            if _was_dropped(raised):
                dropped += 1
                return
            reported = True
            _report(lambda: {"failure": traceback.format_exc()})
            return
        if len(ran) <= FRAMES_COUNTED:
            return
        if draining_since is None:
            draining_since = time.monotonic()
        every_time_arrived = ticks_counted() <= ticks_whose_times_arrived()
        if not every_time_arrived and time.monotonic() - draining_since < DRAIN_DEADLINE_SECONDS:
            return
        reported = True

        def observe() -> dict:
            drawn = _pixels_of(target)
            exported_frame = program.exported(ring)
            counted = sorted(ticks_counted())
            every_tick_sent = set(range(1, max(carrying for carrying, _, _ in gpu_times_carried) + 1))
            return {
                "epoch": program.epoch,
                "frames_ran": len(ran) - 1,
                "dropped": dropped,
                "drain_frames": drain_frames,
                "bytes_after_the_first_frame": ran[0]["bytes"],
                "bytes_after_the_hundredth_frame": ran[FRAMES_COUNTED - 1]["bytes"],
                "bytes_after_settling": ran[FRAMES_COUNTED]["bytes"],
                "ticks": [entry["tick"] for entry in ran],
                "arrivals_of_each_counted_tick": [
                    sum(1 for _, times_tick, _ in gpu_times_carried if times_tick == tick)
                    for tick in counted
                ],
                "arrivals_of_a_dropped_tick": sum(
                    1
                    for _, times_tick, _ in gpu_times_carried
                    if times_tick in every_tick_sent - ticks_counted() and times_tick <= counted[-1]
                ),
                "pass_names_of_each_arrival": sorted(
                    {tuple(names) for _, times_tick, names in gpu_times_carried if times_tick in counted}
                ),
                "a_frame_carried_a_later_ticks_times": any(
                    times_tick > carrying for carrying, times_tick, _ in gpu_times_carried
                ),
                "carried_with_its_own_frame": sum(
                    1 for carrying, times_tick, _ in gpu_times_carried if carrying == times_tick
                ),
                "carried_with_a_later_frame": sum(
                    1 for carrying, times_tick, _ in gpu_times_carried if carrying > times_tick
                ),
                "last_drawn_color": list(_frame_color(FRAMES_COUNTED)),
                "drawn": _region_of(drawn, TARGET_SIDE, TARGET_SIDE)["inside"],
                "exported": _region_of(_pixels_of(exported_frame), TARGET_SIDE, TARGET_SIDE)[
                    "inside"
                ],
            }

        _report(observe)

    return each_frame


@node.meta(description="Declarations the engine refuses raise in the node, naming why")
@node(execution="manual")
def RefusedFrameProgramDeclarationProbe(*, ctx: RuntimeContextFullAccess) -> None:
    """Declares two programs the engine refuses: one whose per-frame uniform buffer is past a
    delta's arena, and one taking a per-frame viewport and scissor of a draw whose render area
    follows the program's extent. Each raises at the end of its declaration scope; reports the
    type and message of each, and that a program declared after a refusal still runs."""

    def observe() -> dict:
        gpu = ctx.gpu_full_access
        large = gpu.create_graphics_kernel(
            color_attachment_formats=[TARGET_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_VERTEX,
            fragment_source=PAINT_FROM_A_LARGE_UNIFORM_FRAGMENT,
            label="frame-program-large-uniform",
        )
        paint = _paint_kernel(gpu)
        target = gpu.acquire_texture(TARGET_SIDE, TARGET_SIDE, TARGET_FORMAT, TARGET_USAGE)
        refusals = {}
        reached_past_the_scope = {}

        over_the_arena = gpu.frame_program("over-the-arena")
        try:
            with over_the_arena.declare() as declaration:
                colors = declaration.per_frame_bytes("colors", bytes(LARGE_UNIFORM_BYTES))
                declaration.draw(
                    large,
                    bindings={"large": colors},
                    color_targets=[target],
                    extent=(TARGET_SIDE, TARGET_SIDE),
                    vertex_count=3,
                    name="large",
                )
            reached_past_the_scope["over_the_arena"] = True
        except Exception as refused:  # noqa: BLE001 — the refusal is the subject
            refusals["over_the_arena"] = [type(refused).__name__, str(refused)]

        scissor_of_the_extent = gpu.frame_program("scissor-of-the-extent")
        try:
            with scissor_of_the_extent.declare(extent=(TARGET_SIDE, TARGET_SIDE)) as declaration:
                viewport_scissor = declaration.per_frame_viewport_scissor("viewport")
                declaration.draw(
                    paint,
                    bindings={},
                    color_targets=[target],
                    extent=declaration.of_the_extent(),
                    vertex_count=3,
                    push_constants=_color_bytes(BLACK),
                    viewport_scissor=viewport_scissor,
                )
            reached_past_the_scope["scissor_of_the_extent"] = True
        except Exception as refused:  # noqa: BLE001 — the refusal is the subject
            refusals["scissor_of_the_extent"] = [type(refused).__name__, str(refused)]

        accepted = gpu.frame_program("accepted-after-the-refusals")
        with accepted.declare() as declaration:
            declaration.draw(
                paint,
                bindings={},
                color_targets=[target],
                extent=(TARGET_SIDE, TARGET_SIDE),
                vertex_count=3,
                push_constants=_color_bytes((0.0, 1.0, 0.0, 1.0)),
            )
        with accepted.frame():
            pass
        return {
            "refusals": refusals,
            "reached_past_the_scope": reached_past_the_scope,
            "epochs_after_the_refusals": [over_the_arena.epoch, scissor_of_the_extent.epoch],
            "accepted_drew": _region_of(_pixels_of(target), TARGET_SIDE, TARGET_SIDE)["inside"],
        }

    _report(observe)


@node.meta(description="A render area following the program's extent, resized and declared again")
@node(execution="manual")
def ResizedFrameProgramProbe(*, ctx: RuntimeContextFullAccess) -> None:
    """Declares a program clearing a 64-pixel square target black, then painting a per-frame color
    over a render area that follows the program's extent. Runs a frame at extent A, one after the
    extent changes to B without declaring again, and one after the program is declared again with
    the painted area fixed at a third shape; reads the target back after each."""

    def observe() -> dict:
        gpu = ctx.gpu_full_access
        paint = _paint_kernel(gpu)
        target = gpu.acquire_texture(TARGET_SIDE, TARGET_SIDE, TARGET_FORMAT, TARGET_USAGE)
        program = gpu.frame_program("resized")
        red, green, blue = (1.0, 0.0, 0.0, 1.0), (0.0, 1.0, 0.0, 1.0), (0.0, 0.0, 1.0, 1.0)

        def declare(painted_extent) -> object:
            extent = painted_extent if isinstance(painted_extent, tuple) else None
            with program.declare(extent=(32, 16) if extent is None else None) as declaration:
                color = declaration.per_frame_bytes("color", _color_bytes(BLACK))
                declaration.draw(
                    paint,
                    bindings={},
                    color_targets=[target],
                    extent=(TARGET_SIDE, TARGET_SIDE),
                    vertex_count=3,
                    push_constants=_color_bytes(BLACK),
                    name="background",
                )
                declaration.draw(
                    paint,
                    bindings={},
                    color_targets=[target],
                    keep=[target],
                    extent=declaration.of_the_extent() if extent is None else extent,
                    vertex_count=3,
                    push_constants=color,
                    name="painted",
                )
            return color

        observed = {}
        color = declare("of the extent")
        observed["epoch_of_the_extent"] = program.epoch
        with program.frame() as frame:
            frame.set(color, _color_bytes(red))
        observed["at_extent_a"] = _region_of(_pixels_of(target), 32, 16)
        with program.frame() as frame:
            frame.set_extent(48, 40)
            frame.set(color, _color_bytes(green))
        observed["after_the_extent_changed"] = _region_of(_pixels_of(target), 48, 40)
        observed["epoch_after_the_extent_changed"] = program.epoch
        color = declare((16, 56))
        observed["epoch_declared_again"] = program.epoch
        with program.frame() as frame:
            frame.set(color, _color_bytes(blue))
        observed["after_the_declaration_again"] = _region_of(_pixels_of(target), 16, 56)
        return observed

    _report(observe)
