# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Probes for a mesh drawn from a Python node the way a scene renderer draws one.

A cube of six coloured faces, out of vertex and index buffers the node made,
placed by a model, view and projection transform in push constants, into a
colour and a depth target it acquired. One probe draws it culled and depth
tested, then with neither, and reports the colours each draw left. The other
deforms the cube each frame the GPU way: the node writes an offset into a
tensor, and the vertex stage reads it as a storage buffer while the cube's own
geometry buffers stay as they were made.

Every probe runs in a node interpreter of its own and reports one
`MARKER:PROBE_RESULT` JSON line.
"""

import json
import math
import os
import struct
import sys
import traceback

import numpy
from tatolab.stream import GpuContextFullAccess, RuntimeContextFullAccess, log, node

RESULT_MARKER = "MARKER:PROBE_RESULT "

TARGET_SIDE = 64
COLOR_ATTACHMENT_FORMAT = "rgba8_unorm"
COLOR_TARGET_TEXTURE_USAGE = ["render_attachment", "texture_binding", "copy_src", "copy_dst"]
DEPTH_TARGET_FORMAT = "depth32_float"
DEPTH_TARGET_USAGE = ["depth_attachment"]
TRANSPARENT_BLACK_RGBA = [0, 0, 0, 0]

# The device torch writes a tensor on: Metal on macOS, CUDA on Linux.
NATURAL_TORCH_DEVICE_TYPE = "mps" if sys.platform == "darwin" else "cuda"

# Each face of the cube: its outward normal, its corners wound counter-clockwise
# seen from outside, and its colour.
CUBE_FACES = [
    ([1, 0, 0], [[1, -1, 1], [1, -1, -1], [1, 1, -1], [1, 1, 1]], [255, 0, 0, 255]),
    ([-1, 0, 0], [[-1, -1, -1], [-1, -1, 1], [-1, 1, 1], [-1, 1, -1]], [0, 255, 255, 255]),
    ([0, 1, 0], [[-1, 1, 1], [1, 1, 1], [1, 1, -1], [-1, 1, -1]], [0, 255, 0, 255]),
    ([0, -1, 0], [[-1, -1, -1], [1, -1, -1], [1, -1, 1], [-1, -1, 1]], [255, 0, 255, 255]),
    ([0, 0, 1], [[-1, -1, 1], [1, -1, 1], [1, 1, 1], [-1, 1, 1]], [0, 0, 255, 255]),
    ([0, 0, -1], [[1, -1, -1], [-1, -1, -1], [-1, 1, -1], [1, 1, -1]], [255, 255, 0, 255]),
]
CUBE_INDEX_COUNT = 36

# The camera stands on +Z, looking down -Z at the cube.
EYE_DISTANCE = 5.0

# Position (three floats) then colour (four floats), 28 bytes a vertex.
CUBE_VERTEX_INPUT = [
    {
        "stride": 28,
        "attributes": [
            {"location": 0, "format": "rgb32_float", "offset": 0},
            {"location": 1, "format": "rgba32_float", "offset": 12},
        ],
    }
]

# The four rows of the model-view-projection transform, 64 bytes of push
# constants.
TRANSFORM_PUSH_CONSTANT_SIZE = 64

_TRANSFORM_AND_VERTEX_SLANG = """\
struct Transform {
    float4 row0;
    float4 row1;
    float4 row2;
    float4 row3;
};
[[vk::push_constant]] ConstantBuffer<Transform> transform;
struct VertexInput {
    [[vk::location(0)]] float3 position : POSITION;
    [[vk::location(1)]] float4 colour : COLOR0;
};
struct Shaded {
    float4 position : SV_Position;
    float4 colour : COLOR0;
};
Shaded placed(float3 model_position, float4 colour) {
    float4 position = float4(model_position, 1.0);
    Shaded shaded;
    shaded.position = float4(
        dot(transform.row0, position),
        dot(transform.row1, position),
        dot(transform.row2, position),
        dot(transform.row3, position));
    shaded.colour = colour;
    return shaded;
}
"""

TRANSFORMED_CUBE_VERTEX_SLANG = _TRANSFORM_AND_VERTEX_SLANG + """\
Shaded main(VertexInput input) {
    return placed(input.position, input.colour);
}
"""

# The tensor the node writes each frame, read by the vertex stage: an offset
# every vertex moves by, in the cube's own space.
DEFORMATION_BINDING = "deformation"

DEFORMED_CUBE_VERTEX_SLANG = _TRANSFORM_AND_VERTEX_SLANG + """\
[[vk::binding(0, 0)]] StructuredBuffer<float> deformation;
Shaded main(VertexInput input) {
    float3 offset = float3(deformation[0], deformation[1], deformation[2]);
    return placed(input.position + offset, input.colour);
}
"""

PASS_THE_COLOUR_THROUGH_FRAGMENT_SLANG = """\
float4 main(float4 position : SV_Position, float4 colour : COLOR0) : SV_Target {
    return colour;
}
"""

# The offsets two frames write into the tensor, moving the cube to the left
# of the frame and then to its right.
OFFSETS_BY_FRAME = [[-1.2, 0.0, 0.0], [1.2, 0.0, 0.0]]


def _report(probe_name: str, observation_body) -> None:
    """One result line per probe — a failure carries its own traceback."""
    try:
        observation = observation_body()
    except BaseException:  # noqa: BLE001 — re-raised by the asserting test
        observation = {"failure": traceback.format_exc()}
    log.info(RESULT_MARKER + json.dumps({"probe": probe_name, "pid": os.getpid(), **observation}))


def _model() -> numpy.ndarray:
    """The cube turned 35° about Y, then tilted 25° about X: three faces face
    the camera and three face away."""
    sin_y, cos_y = math.sin(math.radians(35)), math.cos(math.radians(35))
    sin_x, cos_x = math.sin(math.radians(25)), math.cos(math.radians(25))
    about_y = numpy.array(
        [[cos_y, 0, sin_y, 0], [0, 1, 0, 0], [-sin_y, 0, cos_y, 0], [0, 0, 0, 1]]
    )
    about_x = numpy.array(
        [[1, 0, 0, 0], [0, cos_x, -sin_x, 0], [0, sin_x, cos_x, 0], [0, 0, 0, 1]]
    )
    return about_x @ about_y


def _view_projection() -> numpy.ndarray:
    """A right-handed camera on +Z, projected into Vulkan's clip space: +Y
    down, depth 0 at the near plane and 1 at the far one."""
    near, far = 0.1, 20.0
    focal = 1.0 / math.tan(math.radians(30))
    projection = numpy.array(
        [
            [focal, 0, 0, 0],
            [0, -focal, 0, 0],
            [0, 0, far / (near - far), near * far / (near - far)],
            [0, 0, -1, 0],
        ]
    )
    view = numpy.array([[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, -EYE_DISTANCE], [0, 0, 0, 1]])
    return projection @ view


def transform_push_constants() -> bytes:
    """The model-view-projection transform's four rows, little-endian floats."""
    transform = _view_projection() @ _model()
    return struct.pack("<16f", *transform.astype(numpy.float32).flatten())


def colours_of_the_faces(facing_the_eye: bool) -> "list[list[int]]":
    """The colours of the faces that, turned by the model, point towards the
    eye, or away from it — sorted."""
    model = _model()
    colours = []
    for normal, _, rgba in CUBE_FACES:
        turned_normal = model[:3, :3] @ numpy.array(normal, dtype=float)
        centre = turned_normal  # each face's centre is its normal on the unit cube
        to_the_eye = numpy.array([0.0, 0.0, EYE_DISTANCE]) - centre
        if (float(turned_normal @ to_the_eye) > 0.0) == facing_the_eye:
            colours.append(rgba)
    return sorted(colours)


def cube_vertex_bytes() -> bytes:
    vertices = [
        [*corner, *(channel / 255.0 for channel in rgba)]
        for _, corners, rgba in CUBE_FACES
        for corner in corners
    ]
    return numpy.array(vertices, dtype=numpy.float32).tobytes()


def cube_index_bytes() -> bytes:
    indices = [
        index
        for face in range(len(CUBE_FACES))
        for index in (4 * face, 4 * face + 1, 4 * face + 2, 4 * face, 4 * face + 2, 4 * face + 3)
    ]
    return numpy.array(indices, dtype=numpy.uint16).tobytes()


class _CubeTargets:
    """A colour and a depth target the cube is drawn into, and what a draw left."""

    def __init__(self, gpu: GpuContextFullAccess) -> None:
        self.colour = gpu.acquire_texture(
            TARGET_SIDE, TARGET_SIDE, COLOR_ATTACHMENT_FORMAT, COLOR_TARGET_TEXTURE_USAGE
        )
        self.depth = gpu.acquire_texture(
            TARGET_SIDE, TARGET_SIDE, DEPTH_TARGET_FORMAT, DEPTH_TARGET_USAGE
        )

    def pixels(self) -> numpy.ndarray:
        self.colour.lock(read_only=True)
        try:
            return numpy.array(self.colour.as_numpy(), copy=True).reshape(
                TARGET_SIDE, TARGET_SIDE, 4
            )
        finally:
            self.colour.unlock()


def distinct_colours(pixels: numpy.ndarray) -> "list[list[int]]":
    return sorted({tuple(int(channel) for channel in pixel) for pixel in pixels.reshape(-1, 4)})


@node.meta(description="Draws a cube culled and depth tested, then with neither")
@node(execution="manual")
def DepthTestedCubeDrawProbe(*, ctx: RuntimeContextFullAccess) -> None:
    """Draws the cube out of geometry buffers it made, culled and depth
    tested, and reports the colours left; then draws it with neither, whose
    back faces drawn later paint over near ones, so the first result
    discriminates."""
    gpu = ctx.gpu_full_access

    def observe() -> dict:
        vertices = gpu.create_geometry_buffer(cube_vertex_bytes(), ["vertex"])
        indices = gpu.create_geometry_buffer(cube_index_bytes(), ["index"])
        targets = _CubeTargets(gpu)

        def colours_drawn(cull_mode: str, depth_test: "str | None") -> "list[list[int]]":
            kernel = gpu.create_graphics_kernel(
                color_attachment_formats=[COLOR_ATTACHMENT_FORMAT],
                vertex_source=TRANSFORMED_CUBE_VERTEX_SLANG,
                fragment_source=PASS_THE_COLOUR_THROUGH_FRAGMENT_SLANG,
                push_constant_size=TRANSFORM_PUSH_CONSTANT_SIZE,
                label=f"python-cube-{cull_mode}-{depth_test}",
                cull_mode=cull_mode,
                front_face="counter_clockwise",
                vertex_input=CUBE_VERTEX_INPUT,
                depth_test=depth_test,
            )
            kernel.draw(
                bindings={},
                color_targets=[targets.colour],
                extent=(TARGET_SIDE, TARGET_SIDE),
                push_constants=transform_push_constants(),
                vertex_buffers=[vertices],
                index_buffer=indices,
                index_type="uint16",
                depth_target=targets.depth if depth_test is not None else None,
            )
            return distinct_colours(targets.pixels())

        return {
            "near_faces": colours_of_the_faces(True),
            "back_faces": colours_of_the_faces(False),
            "culled_and_depth_tested": colours_drawn("back", "less"),
            "culled": colours_drawn("back", None),
            "depth_tested": colours_drawn("none", "less"),
            "neither": colours_drawn("none", None),
        }

    _report("DepthTestedCubeDrawProbe", observe)


def _torch_device_unavailable_reason() -> "str | None":
    import torch

    if NATURAL_TORCH_DEVICE_TYPE == "mps" and not torch.backends.mps.is_available():
        return "torch sees no MPS device"
    if NATURAL_TORCH_DEVICE_TYPE == "cuda" and not torch.cuda.is_available():
        return "torch sees no CUDA device"
    return None


def _synchronize_the_torch_device(torch) -> None:
    if NATURAL_TORCH_DEVICE_TYPE == "mps":
        torch.mps.synchronize()
    else:
        torch.cuda.synchronize()


def _mean_column_of_the_cube(pixels: numpy.ndarray) -> "float | None":
    """The mean column of every pixel the cube painted, or `None` for none."""
    painted = numpy.argwhere(pixels[:, :, 3] > 0)
    return float(painted[:, 1].mean()) if len(painted) else None


@node.meta(description="Moves a cube each frame by a tensor its vertex stage reads")
@node(execution="manual")
def TensorDeformedCubeDrawProbe(*, ctx: RuntimeContextFullAccess) -> None:
    """Acquires one tensor and, for each of two frames, writes an offset into
    it and draws the cube out of the same geometry buffers: the vertex stage
    reads the offset as a storage buffer, so the cube moves with no geometry
    rebuilt."""
    import torch

    unavailable = _torch_device_unavailable_reason()
    if unavailable is not None:
        _report("TensorDeformedCubeDrawProbe", lambda: {"torch_device_unavailable": unavailable})
        return
    gpu = ctx.gpu_full_access

    def observe() -> dict:
        kernel = gpu.create_graphics_kernel(
            color_attachment_formats=[COLOR_ATTACHMENT_FORMAT],
            vertex_source=DEFORMED_CUBE_VERTEX_SLANG,
            fragment_source=PASS_THE_COLOUR_THROUGH_FRAGMENT_SLANG,
            push_constant_size=TRANSFORM_PUSH_CONSTANT_SIZE,
            label="python-tensor-deformed-cube",
            cull_mode="back",
            front_face="counter_clockwise",
            vertex_input=CUBE_VERTEX_INPUT,
            depth_test="less",
            bindings={DEFORMATION_BINDING: ("storage_buffer", ["vertex"])},
        )
        vertices = gpu.create_geometry_buffer(cube_vertex_bytes(), ["vertex"])
        indices = gpu.create_geometry_buffer(cube_index_bytes(), ["index"])
        targets = _CubeTargets(gpu)
        frames = []
        with gpu.acquire_storage_buffer([3], "float32") as deformation:
            written = torch.from_dlpack(deformation)
            for offset in OFFSETS_BY_FRAME:
                written.copy_(torch.tensor(offset, dtype=torch.float32))
                _synchronize_the_torch_device(torch)
                kernel.draw(
                    bindings={DEFORMATION_BINDING: deformation},
                    color_targets=[targets.colour],
                    extent=(TARGET_SIDE, TARGET_SIDE),
                    push_constants=transform_push_constants(),
                    vertex_buffers=[vertices],
                    index_buffer=indices,
                    index_type="uint16",
                    depth_target=targets.depth,
                )
                pixels = targets.pixels()
                frames.append(
                    {
                        "offset": offset,
                        "mean_column": _mean_column_of_the_cube(pixels),
                        "colours": distinct_colours(pixels),
                    }
                )
        return {
            "binding_names": list(kernel.binding_names),
            "near_faces": colours_of_the_faces(True),
            "tensor_device": str(written.device),
            "frames": frames,
        }

    _report("TensorDeformedCubeDrawProbe", observe)
