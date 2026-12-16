# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Probes for what a retained frame program reads, each in a node interpreter of its own: a
frame an upstream node published, imported per frame; a temporal history's previous view, never
written and written, through its clear and its selector fallbacks; and a tensor torch wrote on
the CUDA device just before the frame. Each reports one `MARKER:PROBE_RESULT` JSON line, the
pixels each frame drew read back on the CPU.
"""

import json
import os
import struct
import traceback
from typing import Annotated, Callable

from tatolab.sdk import (
    GpuContextFullAccess,
    InputPin,
    RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Texture,
    log,
    node,
)

RESULT_MARKER = "MARKER:PROBE_RESULT "
SIDE = 64
FORMAT = "rgba8_unorm"
TARGET_USAGE = ["render_attachment", "texture_binding", "copy_src", "copy_dst"]
FRAMES_IMPORTED = 3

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

COPY_WHAT_IT_SAMPLES_FRAGMENT = """
[[vk::binding(0, 0)]] Sampler2D source_image;
float4 main(float4 position : SV_Position) : SV_Target0 {
    return source_image.Load(int3(int2(position.xy), 0));
}
"""

PAINT_THE_TENSORS_COLOR_FRAGMENT = """
[[vk::binding(0, 0)]] StructuredBuffer<float> paint_color_tensor;
float4 main(float4 position : SV_Position) : SV_Target0 {
    return float4(paint_color_tensor[0], paint_color_tensor[1], paint_color_tensor[2], paint_color_tensor[3]);
}
"""

RED = (1.0, 0.0, 0.0, 1.0)
GREEN = (0.0, 1.0, 0.0, 1.0)
BLUE = (0.0, 0.0, 1.0, 1.0)
WHITE = (1.0, 1.0, 1.0, 1.0)
BLACK = (0.0, 0.0, 0.0, 1.0)

#: The tensor colors the CUDA probe's frames paint, each a multiple of 1/255 exactly.
TENSOR_COLORS = [(0.2, 0.4, 0.6, 1.0), (0.6, 0.2, 0.4, 1.0), (0.4, 0.6, 0.2, 1.0)]
TENSOR_FRAMES = 12
#: The side of the matrices torch multiplies ahead of each write, so the write lands on the
#: device well after the call that queued it returns.
BUSY_MATRIX_SIDE = 4096
BUSY_MULTIPLICATIONS = 24


def _report(probe_body: Callable[[], dict]) -> None:
    """One result line per probe; a failure carries its traceback."""
    try:
        observation = probe_body()
    except BaseException:  # noqa: BLE001 — re-raised by the asserting test
        observation = {"failure": traceback.format_exc()}
    log.info(RESULT_MARKER + json.dumps({"pid": os.getpid(), **observation}))


def _color_bytes(color: "tuple[float, float, float, float]") -> bytes:
    return struct.pack("<4f", *color)


def _kernel(gpu: GpuContextFullAccess, fragment: str, push_constant_size: int, label: str):
    return gpu.create_graphics_kernel(
        color_attachment_formats=[FORMAT],
        vertex_source=FULL_SCREEN_TRIANGLE_VERTEX,
        fragment_source=fragment,
        push_constant_size=push_constant_size,
        label=label,
    )


def _distinct_pixels_of(texture) -> "list[list[int]]":
    """The distinct pixels of `texture`, read on the CPU."""
    texture.lock(read_only=True)
    try:
        pixels = texture.as_numpy().reshape(-1, 4).tolist()
    finally:
        texture.unlock()
    return sorted({tuple(pixel) for pixel in pixels})


def _halves_of(texture) -> "dict[str, list[list[int]]]":
    """The distinct pixels of the left and the right half of `texture`."""
    texture.lock(read_only=True)
    try:
        pixels = texture.as_numpy()
        halves = {
            "left": sorted({tuple(pixel) for pixel in pixels[:, : SIDE // 2].reshape(-1, 4).tolist()}),
            "right": sorted({tuple(pixel) for pixel in pixels[:, SIDE // 2 :].reshape(-1, 4).tolist()}),
        }
    finally:
        texture.unlock()
    return {half: [list(pixel) for pixel in distinct] for half, distinct in halves.items()}


@node.meta(description="Draws each upstream frame it imports into a frame program")
@node(execution="reactive")
def ImportingFrameProgramReader(
    *,
    ctx: RuntimeContextFullAccess,
    video_from_upstream: InputPin[Annotated[Texture, StreamDelivery("ordered")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Declares a program copying an imported slot into a texture it holds, and runs a first
    frame with the copy disabled and nothing imported; then imports each frame it reads from
    upstream into the slot and runs a frame with the copy enabled; once `FRAMES_IMPORTED` have
    run, reports the halves of its texture."""
    gpu = ctx.gpu_full_access
    copy = _kernel(gpu, COPY_WHAT_IT_SAMPLES_FRAGMENT, 0, "frame-program-copy-the-import")
    target = gpu.acquire_texture(SIDE, SIDE, FORMAT, TARGET_USAGE)
    program = gpu.frame_program("importing")
    with program.declare() as declaration:
        upstream = declaration.imported("upstream", "texture", FORMAT, ["texture_binding"])
        declaration.draw(
            copy,
            bindings={"source_image": upstream},
            color_targets=[target],
            extent=(SIDE, SIDE),
            vertex_count=3,
            name="copy the import",
            enabled_by="copy",
        )
    imported = 0
    importing_nothing_ran = False
    reported = False

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal imported, importing_nothing_ran, reported
        del frame_ctx
        frame = video_from_upstream.read()
        if frame is None or reported:
            return
        try:
            if not importing_nothing_ran:
                with program.frame() as program_frame:
                    program_frame.enable("copy", False)
                importing_nothing_ran = True
            with program.frame() as program_frame:
                program_frame.enable("copy", True)
                program_frame.import_frame(upstream, frame.surface_id)
            imported += 1
        except BaseException:  # noqa: BLE001 — reported for the asserting test
            reported = True
            _report(lambda: {"failure": traceback.format_exc()})
            return
        if imported < FRAMES_IMPORTED:
            return
        reported = True
        _report(
            lambda: {
                "importing_nothing_ran": importing_nothing_ran,
                "frames_imported": imported,
                "halves": _halves_of(target),
            }
        )

    return each_frame


@node.meta(description="A temporal history's previous view through its clear and selector fallbacks")
@node(execution="manual")
def HistoryFallbackFrameProgramProbe(*, ctx: RuntimeContextFullAccess) -> None:
    """Declares two temporal histories. The previous view of `trail` reads black when never
    written; that of `glow` reads, through the selector `glow-or-fallback`, a texture each frame
    paints green. Each frame copies both previous views into textures the node holds, then paints
    both current views the frame's color. Runs a frame painting red, one painting white, and one
    resetting both histories, reading both copies back after each."""

    def observe() -> dict:
        gpu = ctx.gpu_full_access
        paint = _kernel(gpu, PAINT_PUSHED_COLOR_FRAGMENT, 16, "frame-program-paint")
        copy = _kernel(gpu, COPY_WHAT_IT_SAMPLES_FRAGMENT, 0, "frame-program-copy")
        trail_read = gpu.acquire_texture(SIDE, SIDE, FORMAT, TARGET_USAGE)
        glow_read = gpu.acquire_texture(SIDE, SIDE, FORMAT, TARGET_USAGE)
        fallback = gpu.acquire_texture(SIDE, SIDE, FORMAT, TARGET_USAGE)
        history_usage = ["render_attachment", "texture_binding"]
        program = gpu.frame_program("history-fallbacks")

        def draw(declaration, kernel, bindings, target, push_constants=None, name=None) -> None:
            declaration.draw(
                kernel,
                bindings=bindings,
                color_targets=[target],
                extent=(SIDE, SIDE),
                vertex_count=3,
                push_constants=push_constants,
                name=name,
            )

        with program.declare() as declaration:
            color = declaration.per_frame_bytes("color", _color_bytes(BLACK))
            trail_previous, trail_current = declaration.temporal_history("trail", SIDE, SIDE, FORMAT, history_usage)
            glow_previous, glow_current = declaration.temporal_history("glow", SIDE, SIDE, FORMAT, history_usage)
            declaration.when_never_written(trail_previous, clear=list(BLACK))
            glow_or_fallback = declaration.selector("glow-or-fallback", [glow_previous, fallback])
            declaration.when_never_written(glow_previous, selector=glow_or_fallback, reads=fallback)
            draw(declaration, paint, {}, fallback, _color_bytes(GREEN), "paint the fallback")
            draw(declaration, copy, {"source_image": trail_previous}, trail_read, name="read trail")
            draw(declaration, copy, {"source_image": glow_or_fallback}, glow_read, name="read glow")
            draw(declaration, paint, {}, trail_current, color, "paint trail")
            draw(declaration, paint, {}, glow_current, color, "paint glow")

        observed = {}
        for frame_name, frame_color, reset in (
            ("first", RED, False),
            ("second", WHITE, False),
            ("reset", BLUE, True),
        ):
            with program.frame() as frame:
                frame.set(color, _color_bytes(frame_color))
                if reset:
                    frame.reset_history("trail")
                    frame.reset_history("glow")
            observed[frame_name] = {
                "trail": [list(pixel) for pixel in _distinct_pixels_of(trail_read)],
                "glow": [list(pixel) for pixel in _distinct_pixels_of(glow_read)],
            }
        return observed

    _report(observe)


@node.meta(description="A frame program reads a tensor torch wrote on the CUDA device just before it")
@node(execution="manual")
def TensorWrittenBeforeAFrameProgramProbe(*, ctx: RuntimeContextFullAccess) -> None:
    """Declares two programs painting a texture the color a tensor storage buffer holds: one binds
    the tensor, the other chooses it as the second candidate of a selector. Before each frame,
    torch queues a long run of multiplications on the CUDA device and then writes the frame's
    color into the tensor, without synchronizing; the frame must draw that color. Reports each
    frame's drawn pixels, or that this process has no CUDA device to write the tensor on."""
    try:
        import torch

        cuda_device_here = torch.cuda.is_available()
    except ImportError:
        cuda_device_here = False
    if not cuda_device_here:
        _report(lambda: {"no_cuda_device_here": "this process has no CUDA device to write the tensor on"})
        return

    def observe() -> dict:
        import torch

        gpu = ctx.gpu_full_access
        paint = _kernel(gpu, PAINT_THE_TENSORS_COLOR_FRAGMENT, 0, "frame-program-paint-the-tensor")
        target = gpu.acquire_texture(SIDE, SIDE, FORMAT, TARGET_USAGE)
        busy = torch.randn(BUSY_MATRIX_SIDE, BUSY_MATRIX_SIDE, device="cuda")
        # On the device ahead of the frames: a copy from the host would block the CPU until the
        # work queued before it finished, and the frame would never run ahead of the write.
        colors_on_the_device = {
            color: torch.tensor(color, dtype=torch.float32, device="cuda") for color in TENSOR_COLORS
        }
        torch.cuda.synchronize()

        def write_after_a_long_run_of_work(tensor_surface, color) -> None:
            product = busy
            for _ in range(BUSY_MULTIPLICATIONS):
                product = product @ busy
            torch.from_dlpack(tensor_surface).copy_(
                colors_on_the_device[color] + torch.nan_to_num(product[0, :4]) * 0.0
            )

        def run_frames(program, written) -> "list[dict]":
            drawn = []
            for frame_index in range(TENSOR_FRAMES):
                tensor_color = TENSOR_COLORS[frame_index % len(TENSOR_COLORS)]
                write_after_a_long_run_of_work(written, tensor_color)
                with program.frame():
                    pass
                drawn.append(
                    {
                        "expected": [round(channel * 255) for channel in tensor_color],
                        "drawn": [list(pixel) for pixel in _distinct_pixels_of(target)],
                    }
                )
            return drawn

        with (
            gpu.acquire_storage_buffer([4], "float32") as bound_tensor,
            gpu.acquire_storage_buffer([4], "float32") as first_candidate,
            gpu.acquire_storage_buffer([4], "float32") as chosen_candidate,
        ):
            # The first candidate is never handed to torch, so ordering it, as every bound
            # surface is ordered, orders nothing: only ordering the chosen one orders its write.
            for tensor_surface in (bound_tensor, chosen_candidate):
                torch.from_dlpack(tensor_surface).copy_(torch.tensor(BLACK, dtype=torch.float32))
            torch.cuda.synchronize()
            bound = gpu.frame_program("tensor-bound-by-the-draw")
            with bound.declare() as declaration:
                declaration.draw(
                    paint,
                    bindings={"paint_color_tensor": bound_tensor},
                    color_targets=[target],
                    extent=(SIDE, SIDE),
                    vertex_count=3,
                )
            chosen = gpu.frame_program("tensor-a-selector-chooses")
            with chosen.declare() as declaration:
                tensor_source = declaration.selector("tensor-source", [first_candidate, chosen_candidate])
                declaration.draw(
                    paint,
                    bindings={"paint_color_tensor": tensor_source},
                    color_targets=[target],
                    extent=(SIDE, SIDE),
                    vertex_count=3,
                )
            with chosen.frame() as frame:
                frame.choose(tensor_source, chosen_candidate)
            return {
                "bound": run_frames(bound, bound_tensor),
                "chosen_through_a_selector": run_frames(chosen, chosen_candidate),
            }

    _report(observe)
