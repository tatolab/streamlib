# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Probes for a volume texture and an OCIO transform run on the GPU from Python.

`VolumeSliceProbe` acquires a volume, draws each slice its own shade and reads
the middle of each slice back in three dimensions. `OcioMatchProbe` draws an
8-bit sRGB ramp through OCIO's ACES 2.0 display transform with a live exposure,
and through a live grade followed by a `.cube` 3D LUT, reads each result back,
and compares it with OCIO's own CPU result at the same live values, for two
frames whose live values differ, on the same kernels.
"""

import struct
import sys
import tempfile
from collections.abc import Callable
from pathlib import Path

import numpy
import PyOpenColorIO as OCIO
from tatolab.stream import RuntimeContextFullAccess, RuntimeContextLimitedAccess, node

from graphics_kernel_probes import COLOR_ATTACHMENT_FORMAT, FULL_SCREEN_TRIANGLE_VERTEX_SLANG, _report

# The OCIO transform lives in the Core Nodes project, beside the nodes that use it.
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "packages" / "tatolab-core-nodes"))
from core_nodes import ocio_transform  # noqa: E402

VOLUME_SIDE = 4
VOLUME_DEPTH = 6
RAMP_SIDE = 32

PAINT_THE_SLICE_FRAGMENT_SLANG = """\
struct Slice { uint index; };
[[vk::push_constant]] ConstantBuffer<Slice> slice;
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    return float4(float(slice.index * 40u) / 255.0, 0.0, 0.0, 1.0);
}
"""

READ_EACH_SLICE_FRAGMENT_SLANG = """\
[[vk::binding(0, 0)]] Sampler3D volume;
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    float slice = (floor(fragment_position.x) + 0.5) / 6.0;
    return volume.SampleLevel(float3(0.5, 0.5, slice), 0.0);
}
"""


def _read_back(texture, width: int, height: int) -> numpy.ndarray:
    texture.lock(read_only=True)
    try:
        return numpy.array(texture.as_numpy()[:height, :width], dtype=numpy.int32)
    finally:
        texture.unlock()


@node(execution="continuous", interval_ms=10)
def VolumeSliceProbe(*, ctx: RuntimeContextFullAccess) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Draws each slice of a volume its own shade, reads each slice's middle back
    as a `Sampler3D`, and reports the red of each."""

    def observe() -> dict:
        gpu = ctx.gpu_full_access
        volume = gpu.acquire_texture(
            VOLUME_SIDE, VOLUME_SIDE, COLOR_ATTACHMENT_FORMAT, ["render_attachment", "texture_binding"], depth=VOLUME_DEPTH
        )
        paint = gpu.create_graphics_kernel(
            color_attachment_formats=[COLOR_ATTACHMENT_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_VERTEX_SLANG,
            fragment_source=PAINT_THE_SLICE_FRAGMENT_SLANG,
            push_constant_size=4,
            label="python-volume-paint-slice",
        )
        for index in range(VOLUME_DEPTH):
            paint.draw(
                bindings={},
                color_targets=[volume],
                extent=(VOLUME_SIDE, VOLUME_SIDE),
                vertex_count=3,
                push_constants=struct.pack("<I", index),
                color_target_array_layers=[index],
            )
        strip = gpu.acquire_texture(VOLUME_DEPTH, 1, COLOR_ATTACHMENT_FORMAT, ["render_attachment", "texture_binding"])
        gpu.create_graphics_kernel(
            color_attachment_formats=[COLOR_ATTACHMENT_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_VERTEX_SLANG,
            fragment_source=READ_EACH_SLICE_FRAGMENT_SLANG,
            label="python-volume-read-each-slice",
        ).draw(bindings={"volume": volume}, color_targets=[strip], extent=(VOLUME_DEPTH, 1), vertex_count=3)
        return {"red_by_slice": _read_back(strip, VOLUME_DEPTH, 1)[0, :, 0].tolist()}

    # Kernels are made in the node's body, where its full GPU access is.
    _report(observe)
    return lambda ctx: None


def _ramp() -> numpy.ndarray:
    y, x = numpy.mgrid[0:RAMP_SIDE, 0:RAMP_SIDE]
    return numpy.stack(
        [(x * 8) % 256, (y * 8) % 256, ((x + y) * 4) % 256, numpy.full_like(x, 255)], axis=-1
    ).astype(numpy.uint8)


def _a_cube_file(folder: Path) -> str:
    size = 17
    lines = [f"LUT_3D_SIZE {size}"]
    for blue in range(size):
        for green in range(size):
            for red in range(size):
                lines.append(f"{(red / (size - 1)) ** 2:.6f} {green / (size - 1):.6f} {(blue / (size - 1)) ** 0.5:.6f}")
    cube = folder / "look.cube"
    cube.write_text("\n".join(lines) + "\n")
    return str(cube)


def _transforms(folder: Path) -> dict:
    studio = OCIO.Config.CreateFromBuiltinConfig("studio-config-latest")
    exposure = OCIO.ExposureContrastTransform()
    exposure.makeExposureDynamic()
    aces = OCIO.GroupTransform()
    aces.appendTransform(exposure)
    aces.appendTransform(OCIO.ColorSpaceTransform("sRGB - Texture", "ACEScg"))
    aces.appendTransform(OCIO.DisplayViewTransform("ACEScg", "sRGB - Display", "ACES 2.0 - SDR 100 nits (Rec.709)"))
    grade = OCIO.GradingPrimaryTransform(OCIO.GRADING_LOG)
    grade.makeDynamic()
    look = OCIO.GroupTransform()
    look.appendTransform(grade)
    look.appendTransform(OCIO.FileTransform(_a_cube_file(folder), interpolation=OCIO.INTERP_LINEAR))
    return {"aces_display": (studio, aces), "grade_then_cube": (OCIO.Config.CreateRaw(), look)}


def _set_live_value(name: str, frame: int, properties) -> None:
    for live in properties:
        if name == "aces_display":
            live.setDouble((-1.0, 0.75)[frame])
        else:
            primary = live.getGradingPrimary()
            primary.saturation = (0.3, 1.4)[frame]
            live.setGradingPrimary(primary)


@node(execution="continuous", interval_ms=10)
def OcioMatchProbe(*, ctx: RuntimeContextFullAccess) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Runs each OCIO transform over the ramp on the GPU for two frames of live
    values, and reports how far each frame is from OCIO's CPU result."""

    def observe() -> dict:
        gpu = ctx.gpu_full_access
        source = gpu.acquire_texture(RAMP_SIDE, RAMP_SIDE, COLOR_ATTACHMENT_FORMAT, ["texture_binding"])
        source.lock(read_only=False)
        try:
            source.as_numpy()[:] = _ramp()
        finally:
            source.unlock()
        observed = {}
        with tempfile.TemporaryDirectory() as folder:
            for name, (config, transform) in _transforms(Path(folder)).items():
                gpu_transform = ocio_transform.OcioGpuTransform(gpu, config, transform, COLOR_ATTACHMENT_FORMAT, label=name)
                cpu = config.getProcessor(transform).getDefaultCPUProcessor()
                kind = OCIO.DYNAMIC_PROPERTY_EXPOSURE if name == "aces_display" else OCIO.DYNAMIC_PROPERTY_GRADING_PRIMARY
                target = gpu.acquire_texture(RAMP_SIDE, RAMP_SIDE, COLOR_ATTACHMENT_FORMAT, ["render_attachment", "texture_binding"])
                frames = []
                for frame in range(2):
                    _set_live_value(name, frame, [gpu_transform.dynamic_property(kind), cpu.getDynamicProperty(kind)])
                    gpu_transform.kernel.draw(**gpu_transform.draw_arguments(source, target, (RAMP_SIDE, RAMP_SIDE)))
                    got = _read_back(target, RAMP_SIDE, RAMP_SIDE)[..., :3]
                    pixels = (_ramp().astype(numpy.float32) / 255.0).reshape(-1, 4).copy()
                    cpu.applyRGBA(pixels)
                    want = numpy.rint(numpy.clip(pixels.reshape(RAMP_SIDE, RAMP_SIDE, 4), 0.0, 1.0) * 255.0)
                    frames.append((got, int(numpy.abs(got - want[..., :3].astype(numpy.int32)).max())))
                observed[name] = {
                    "largest_difference_by_frame": [difference for _, difference in frames],
                    "frames_differ": bool((frames[0][0] != frames[1][0]).any()),
                    "lookup_tables": len(gpu_transform.shader.tables),
                    "volumes": len(gpu_transform.shader.volumes),
                }
        return observed

    # Kernels are made in the node's body, where its full GPU access is.
    _report(observe)
    return lambda ctx: None
