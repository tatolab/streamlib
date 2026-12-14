# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A GPU node's pictures, each read in another process the moment it arrives, are fully drawn.

The source draws its frame number over the whole picture behind a deliberately slow pass the
frame-number pass samples, and stamps the frame number into the frame's timestamp. Each reader
checks every pixel of every frame it receives against the frame number the timestamp names: on
the CPU through its own door, after a GPU node in another helper drew the frame again, and
through a device export of the surface into another process's own device.
"""

import json
import os
import struct
import traceback
from typing import Annotated, Callable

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

RESULT_MARKER = "MARKER:PROBE_RESULT "
PICTURE_FORMAT = "rgba8_unorm"
PICTURE_USAGE = ["render_attachment", "texture_binding"]
PICTURE_SIDE = 128
#: How many frames each reader checks before it reports.
FRAMES_CHECKED = 24
#: Nanoseconds of timestamp per frame number, so a frame's number is its timestamp over this.
TIMESTAMP_NS_PER_FRAME = 1_000_000
#: The loop the slow pass runs for each pixel, long enough that a picture read before the GPU
#: finished would still hold the frame before.
SLOW_PASS_STEPS = 600

SLOW_PICTURE_BINDING = "slow_picture"
FRAME_PICTURE_BINDING = "frame_picture"

FULL_SCREEN_TRIANGLE_VERTEX = """
float4 main(uint corner : SV_VulkanVertexID) : SV_Position {
    float2 at = float2(float((corner << 1u) & 2u), float(corner & 2u));
    return float4(at * 2.0 - 1.0, 0.0, 1.0);
}
"""
SLOW_FRAGMENT = """
float4 main(float4 position : SV_Position) : SV_Target0 {
    float wandering = position.x * 0.013 + position.y * 0.007;
    for (int step = 0; step < %d; step++) {
        wandering = frac(sin(wandering * 12.9898 + float(step)) * 43758.5453);
    }
    return float4(wandering, wandering, wandering, 1.0);
}
""" % SLOW_PASS_STEPS
FRAME_NUMBER_FRAGMENT = """
struct FrameNumber {
    float value;
};
[[vk::push_constant]] ConstantBuffer<FrameNumber> frame_number;
[[vk::binding(0, 0)]] Sampler2D %s;

float4 main(float4 position : SV_Position) : SV_Target0 {
    // Read so the pass waits on the slow one; the value it adds is always 0.
    float slow = %s.Load(int3(int2(position.xy), 0)).r;
    return float4(frame_number.value / 255.0 + min(slow, 0.0), 0.0, 0.0, 1.0);
}
""" % (SLOW_PICTURE_BINDING, SLOW_PICTURE_BINDING)
REDRAW_FRAGMENT = """
[[vk::binding(0, 0)]] Sampler2D %s;

float4 main(float4 position : SV_Position) : SV_Target0 {
    return %s.Load(int3(int2(position.xy), 0));
}
""" % (FRAME_PICTURE_BINDING, FRAME_PICTURE_BINDING)


def red_of_frame(frame_number: int) -> int:
    """The red every pixel of frame `frame_number` holds, off zero so a picture never drawn
    cannot pass for frame 0."""
    return 10 + frame_number % 200


def frame_number_of(timestamp_ns: int) -> int:
    return timestamp_ns // TIMESTAMP_NS_PER_FRAME


def _report(probe: str, observation: dict) -> None:
    log.info(RESULT_MARKER + json.dumps({"probe": probe, "pid": os.getpid(), **observation}))


class FramesChecked:
    """The frames one reader checked: how many, which held a pixel of another frame, and the
    first such pixel."""

    def __init__(self, probe: str) -> None:
        self.probe = probe
        self.checked = 0
        self.frames_holding_another_frame: "list[int]" = []
        self.first_wrong: "dict | None" = None
        self.reported = False

    def check(self, timestamp_ns: int, red: "numpy.ndarray") -> None:
        """Check `red`, every pixel's red channel, against the frame `timestamp_ns` names; report
        once `FRAMES_CHECKED` frames are checked."""
        if self.reported:
            return
        frame_number = frame_number_of(timestamp_ns)
        expected = red_of_frame(frame_number)
        wrong = int(numpy.count_nonzero(red != expected))
        if wrong:
            self.frames_holding_another_frame.append(frame_number)
            if self.first_wrong is None:
                self.first_wrong = {
                    "frame_number": frame_number,
                    "expected_red": expected,
                    "pixels_wrong": wrong,
                    "reds_seen": sorted({int(value) for value in numpy.unique(red)})[:8],
                }
        self.checked += 1
        if self.checked == FRAMES_CHECKED:
            self.reported = True
            _report(
                self.probe,
                {
                    "frames_checked": self.checked,
                    "frames_holding_another_frame": self.frames_holding_another_frame,
                    "first_wrong": self.first_wrong,
                },
            )

    def failed(self) -> None:
        if not self.reported:
            self.reported = True
            _report(self.probe, {"failure": traceback.format_exc()})


@node(execution="continuous", interval_ms=10)
def FrameNumberBehindASlowPass(
    *,
    ctx: RuntimeContextFullAccess,
    picture: OutputPin[Annotated[Texture, TexturePixelFormats(PICTURE_FORMAT)]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Draws the slow pass, then its frame number over the whole picture from it, as one
    batch each frame, and hands the picture on stamped with the frame number."""
    gpu_full = ctx.gpu_full_access
    slow_kernel = gpu_full.create_graphics_kernel(
        color_attachment_formats=[PICTURE_FORMAT],
        vertex_source=FULL_SCREEN_TRIANGLE_VERTEX,
        fragment_source=SLOW_FRAGMENT,
        label="picture-read-before-drawn-slow",
    )
    frame_number_kernel = gpu_full.create_graphics_kernel(
        color_attachment_formats=[PICTURE_FORMAT],
        vertex_source=FULL_SCREEN_TRIANGLE_VERTEX,
        fragment_source=FRAME_NUMBER_FRAGMENT,
        bindings={SLOW_PICTURE_BINDING: ("sampled_texture", ["fragment"])},
        push_constant_size=4,
        label="picture-read-before-drawn-frame-number",
    )
    slow_picture = gpu_full.acquire_texture(PICTURE_SIDE, PICTURE_SIDE, PICTURE_FORMAT, PICTURE_USAGE)
    ring = NodeOutputTextureRing(PICTURE_FORMAT, PICTURE_USAGE)
    frame_number = 0

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal frame_number
        frame_number += 1
        gpu = frame_ctx.gpu_limited_access
        slot = ring.next_texture_for_this_frame(gpu, PICTURE_SIDE, PICTURE_SIDE)
        extent = (PICTURE_SIDE, PICTURE_SIDE)
        with gpu.pass_list() as frame_passes:
            frame_passes.draw(slow_kernel, bindings={}, color_targets=[slow_picture], extent=extent, vertex_count=3)
            frame_passes.draw(
                frame_number_kernel,
                bindings={SLOW_PICTURE_BINDING: slow_picture},
                color_targets=[slot],
                extent=extent,
                vertex_count=3,
                push_constants=struct.pack("<f", float(red_of_frame(frame_number))),
            )
        picture.write(
            TextureToWrite.of_texture(slot, ColorInfo()), timestamp_ns=frame_number * TIMESTAMP_NS_PER_FRAME
        )

    return each_frame


@node(execution="reactive")
def ChecksFrameNumbersOnTheCpu(
    *,
    probe: Input[str] = Input("cpu readback"),
    picture: InputPin[Annotated[Texture, StreamDelivery("ordered")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Reads each frame on the CPU the moment it arrives and checks its every pixel, reporting
    under `probe`."""
    checked: "FramesChecked | None" = None

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal checked
        if checked is None:
            checked = FramesChecked(probe.get())
        frame = picture.read()
        if frame is None or checked.reported:
            return
        try:
            with frame.cpu() as host_pixels:
                red = numpy.array(host_pixels, copy=True)[:PICTURE_SIDE, :PICTURE_SIDE, 0]
            checked.check(frame.timestamp_ns, red)
        except BaseException:  # noqa: BLE001 — reported for the asserting test
            checked.failed()

    return each_frame


@node(execution="reactive")
def RedrawsFramesOnTheGpu(
    *,
    ctx: RuntimeContextFullAccess,
    picture: InputPin[Annotated[Texture, StreamDelivery("ordered")]],
    redrawn: OutputPin[Annotated[Texture, TexturePixelFormats(PICTURE_FORMAT)]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Draws each frame it receives again, in its own helper, the moment it arrives, and hands
    the redrawn picture on with the frame's timestamp."""
    kernel = ctx.gpu_full_access.create_graphics_kernel(
        color_attachment_formats=[PICTURE_FORMAT],
        vertex_source=FULL_SCREEN_TRIANGLE_VERTEX,
        fragment_source=REDRAW_FRAGMENT,
        bindings={FRAME_PICTURE_BINDING: ("sampled_texture", ["fragment"])},
        label="picture-read-before-drawn-redraw",
    )
    ring = NodeOutputTextureRing(PICTURE_FORMAT, PICTURE_USAGE)

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        frame = picture.read()
        if frame is None:
            return
        gpu = frame_ctx.gpu_limited_access
        slot = ring.next_texture_for_this_frame(gpu, PICTURE_SIDE, PICTURE_SIDE)
        with gpu.pass_list() as frame_passes:
            frame_passes.draw(
                kernel,
                bindings={FRAME_PICTURE_BINDING: frame.surface_id},
                color_targets=[slot],
                extent=(PICTURE_SIDE, PICTURE_SIDE),
                vertex_count=3,
            )
        redrawn.write(TextureToWrite.of_texture(slot, ColorInfo()), timestamp_ns=frame.timestamp_ns)

    return each_frame


@node(execution="reactive")
def ChecksFrameNumbersThroughADeviceExport(
    *,
    ctx: RuntimeContextFullAccess,
    picture: InputPin[Annotated[Texture, StreamDelivery("ordered")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Imports each frame's surface into this process's own device through DLPack the moment it
    arrives and checks its every pixel there; reports that it cannot where this process has no
    such device."""
    checked = FramesChecked("device export")
    try:
        import torch

        device_export_available = torch.cuda.is_available()
    except ImportError:
        device_export_available = False
    if not device_export_available:
        checked.reported = True
        _report(checked.probe, {"skipped": "this process has no CUDA device to export the surface into"})

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        frame = picture.read()
        if frame is None or checked.reported:
            return
        try:
            import torch

            with frame_ctx.gpu_limited_access.resolve_surface(frame.surface_id) as resolved:
                resolved.lock()
                try:
                    red = torch.from_dlpack(resolved)[:PICTURE_SIDE, :PICTURE_SIDE, 0].to("cpu").numpy()
                finally:
                    resolved.unlock()
            checked.check(frame.timestamp_ns, red)
        except BaseException:  # noqa: BLE001 — reported for the asserting test
            checked.failed()

    return each_frame
