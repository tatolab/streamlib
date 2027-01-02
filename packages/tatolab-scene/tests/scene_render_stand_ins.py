# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The stand-ins a Scene Render node's tests run it against: its inputs and outputs, a GPU that
keeps what it is handed, and the rooms they open."""

from __future__ import annotations

import contextlib
import re
import time
from collections.abc import Iterator
from pathlib import Path
from types import SimpleNamespace
from typing import Any, Callable, Sequence

import numpy
from materialx_stand_ins import MOST_COLOR_TARGETS
from scene_render_frame_program_stand_in import FrameDroppedStandIn, FrameProgramStandIn
from tatolab.scene import SceneRender
from tatolab.scene.scene_state import AddedObject
from tatolab.sdk import Color, Transform, performance

#: The most textures of one shape a frame program copies into that one node may hold, as the
#: engine counts them.
TEXTURES_A_FRAME_PROGRAM_COPIES_INTO_ONE_NODE_MAY_HOLD_OF_ONE_SHAPE = 40
#: The most textures of one shape one node may hold beside those and the ones a frame program declares, as
#: the engine counts them.
TEXTURES_ONE_NODE_MAY_HOLD_OF_ONE_SHAPE = 16

A_ROOM_WITH_A_FLOOR_USDA = """#usda 1.0
(
    upAxis = "Y"
)

def Xform "World"
{
    def Mesh "Floor"
    {
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
        point3f[] points = [(-1, 0, -1), (1, 0, -1), (1, 0, 1), (-1, 0, 1)]
    }
}
"""

THE_FLOOR_RAISED = """#usda 1.0

over "World"
{
    over "Floor"
    {
        double3 xformOp:translate = (0, 2, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }
}
"""

#: The floor raised and painted, which a drawing of the whole stage alone takes up.
THE_FLOOR_RAISED_AND_PAINTED = THE_FLOOR_RAISED.replace(
    "        double3", "        color3f[] primvars:displayColor = [(1, 0, 0)]\n        double3"
)


class ValueInput:
    def __init__(self, value: Any) -> None:
        self.value = value

    def get(self) -> Any:
        return self.value


class StatesArriving:
    """A Scene Render's `scene` pin: each read hands on the next state that arrived."""

    def __init__(self) -> None:
        self.waiting: "list[Any]" = []

    def read(self) -> Any:
        return self.waiting.pop(0) if self.waiting else None


class StorageBufferStandIn:
    """A tensor storage buffer, as `acquire_storage_buffer` hands one over."""

    def __init__(self, shape: "list[int]", dtype: str) -> None:
        self.shape, self.dtype = list(shape), dtype
        self.surface_id = f"storage-{dtype}{self.shape}"
        self.closed = False
        self.values = numpy.zeros(self.shape, dtype)
        self.locked = False
        self.writes = 0

    def lock(self, read_only: bool = True) -> None:
        self.locked = True
        self.writes += 0 if read_only else 1

    def as_numpy(self) -> Any:
        assert self.locked
        return self.values

    def unlock(self) -> None:
        self.locked = False

    def close(self) -> None:
        self.closed = True


class RecordingOutputPin:
    def __init__(self) -> None:
        self.writes: "list[Any]" = []
        self.stamps: "list[int | None]" = []

    def write(self, value: Any, timestamp_ns: "int | None" = None, **keywords: Any) -> None:
        del keywords
        self.writes.append(value)
        self.stamps.append(timestamp_ns)


class TextureStandIn:
    """A texture whose pixels are a numpy array, as `as_numpy` hands them over."""

    DTYPES = {
        "rgba32_float": numpy.float32,
        "rgba16_float": numpy.float16,
        "rgba8_unorm": numpy.uint8,
        "r32_float": numpy.float32,
    }

    def __init__(
        self,
        width: int,
        height: int,
        texture_format: str,
        usage: "list[str]",
        mip_level_count: int = 1,
        cube: bool = False,
    ) -> None:
        self.width, self.height, self.format, self.usage = width, height, texture_format, usage
        self.mip_level_count, self.cube = mip_level_count, cube
        # How many times the engine filled its chain.
        self.fills = 0
        # A one-channel texture reads as rows of single numbers, as the runtime hands it over.
        shape = (height, width) if texture_format == "r32_float" else (height, width, 4)
        self.pixels = numpy.zeros(shape, self.DTYPES.get(texture_format, numpy.float32))
        self.locked_for_writing = False
        self.locked = False
        # How many times its CPU door was opened, which waits on the frames the GPU still runs.
        self.locks = 0
        self.writes = 0
        self.closed = False
        self.surface_id = f"{texture_format}-{width}x{height}"
        # The surface last copied into it.
        self.copied_from: "str | None" = None
        # Whether it was acquired as a texture a frame program copies into.
        self.copied_into_by_a_frame_program = False
        self.stays_in_the_node = False
        self.held_by_a_frame_program = False

    def lock(self, read_only: bool = True) -> None:
        assert self.mip_level_count == 1 and not self.cube, "a chained texture or cube has no CPU doors"
        self.locks += 1
        self.locked, self.locked_for_writing = True, not read_only
        self.writes += 0 if read_only else 1

    def as_numpy(self) -> Any:
        assert self.locked
        return self.pixels

    def unlock(self) -> None:
        self.locked = self.locked_for_writing = False

    def fill_every_level_with_the_blocks_of(self, source: "TextureStandIn") -> None:
        """What the engine makes of a copy into a block-compressed texture: a pixel of `source` is a
        block, those of each level after the level before's."""
        levels = [(max(self.width >> level, 1), max(self.height >> level, 1)) for level in range(self.mip_level_count)]
        in_blocks = [((width + 3) // 4, (height + 3) // 4) for width, height in levels]
        across = in_blocks[0][0]
        rows = -(-sum(width * height for width, height in in_blocks) // across)
        assert (source.width, source.height, source.format) == (across, rows, "rgba32_float")
        assert set(self.usage) == {"texture_binding", "copy_dst"}, "nothing draws into blocks"
        self.blocks = source.pixels.tobytes()
        self.writes += 1

    def close(self) -> None:
        self.closed = True


class GeometryBufferStandIn:
    """A geometry buffer whose bytes are kept, counting each time they are written."""

    def __init__(self, data: bytes, usage: "list[str]") -> None:
        self.data, self.usage = bytearray(data), usage
        self.writes = 1
        #: The meshes named in it each time they were, by the vertex each starts at.
        self.meshes_named: "list[dict[int, str]]" = []

    @property
    def byte_size(self) -> int:
        return len(self.data)

    def write(self, data: bytes, offset: int = 0) -> None:
        assert offset + len(data) <= len(self.data)
        self.data[offset : offset + len(data)] = data
        self.writes += 1

    def name_the_meshes(self, first_vertices: "list[int]", names: "list[str]") -> None:
        self.meshes_named.append(dict(zip(first_vertices, names, strict=True)))

    def floats(self) -> "list[float]":
        return numpy.frombuffer(bytes(self.data), dtype="<f4").tolist()


class PassListStandIn:
    """A pass list that runs its copies and draws, in order, when its `with` block ends without
    raising, and records the kernels it drew; then the engine's CPU took `THROUGH_THE_SUBMIT_MS` up to the submission and waited `GPU_WAIT_MS` on the GPU,
    and the rest of the split took the times below."""

    THROUGH_THE_SUBMIT_MS = 0.125
    GPU_WAIT_MS = 2.5
    BUILDING_MS = 0.5
    WIRE_MS = 0.75
    PARENT_DECODE_MS = 0.0625
    BINDING_RESOLUTION_MS = 0.375
    PARENT_OTHER_MS = 0.03125
    #: When each batch's request leaves and its reply returns, on the engine's clock.
    SENT_NS = 5_000_000
    RETURNED_NS = 15_000_000
    #: The most draws of one kernel a batch holds, as the engine counts them.
    DRAWS_OF_ONE_KERNEL = 16

    def __init__(self, gpu: "GpuStandIn") -> None:
        self.gpu = gpu
        self.batches = gpu.batches
        self.recorded: "list[tuple[Any, dict[str, Any]]]" = []
        # Each pass in call order: a draw's kernel and arguments, or a copy's source and
        # destination, by the name it was given.
        self.passes: "list[tuple[str, Any, Any, str | None]]" = []
        self.cpu_ms_through_the_submit: "float | None" = None
        self.gpu_wait_ms: "float | None" = None
        self.building_ms: "float | None" = None
        self.wire_ms: "float | None" = None
        self.parent_decode_ms: "float | None" = None
        self.binding_resolution_ms: "float | None" = None
        self.parent_other_ms: "float | None" = None
        self.sent_ns: "int | None" = None
        self.returned_ns: "int | None" = None

    def __enter__(self) -> "PassListStandIn":
        return self

    def draw(self, kernel: Any, name: "str | None" = None, **arguments: Any) -> None:
        drawn_before = sum(kernel is drawn for drawn, _ in self.recorded)
        assert drawn_before < self.DRAWS_OF_ONE_KERNEL, "one kernel drawn more often than a list holds"
        self.recorded.append((kernel, arguments))
        self.passes.append(("draw", kernel, arguments, name))

    def copy(self, source: Any, destination: Any, name: "str | None" = None) -> None:
        self.passes.append(("copy", source, destination, name))

    def __exit__(self, exception_type: Any, *rest: Any) -> None:
        if exception_type is not None:
            return
        # A list of copies out of pixel buffers, and of what a texture held before one lands in it,
        # fills textures from the CPU: it is counted apart from the batches of draws, and refused
        # only by a refused fill.
        copies_alone = all(kind == "copy" for kind, *_ in self.passes)
        out_of_pixel_buffers = copies_alone and [
            getattr(first, "surface_id", first) in self.gpu.pixel_buffers for _, first, *_ in self.passes
        ]
        if out_of_pixel_buffers and any(out_of_pixel_buffers):
            if self.gpu.refusing == "fill":
                self.gpu.refusing = None
                raise RuntimeError("the GPU refused the fill")
            if self.gpu.refusing == "fill past the budget":
                self.gpu.refusing = None
                raise FrameDroppedStandIn("the fill's frame has two frames on the GPU already")
            for (_, first, second, _), out_of_a_pixel_buffer in zip(self.passes, out_of_pixel_buffers):
                if out_of_a_pixel_buffer:
                    self.gpu.copy_surface_to_surface(first.surface_id, second)
                    continue
                assert "copy_src" in first.usage and "copy_dst" in second.usage
                assert not first.closed and not second.closed
                second.pixels[...] = first.pixels
            self.gpu.fills.append([second for _, _, second, _ in self.passes])
            return
        # As the engine, every copy is checked before anything is recorded: a refused one, or a
        # refused batch, runs no draw and no copy.
        copies = any(kind == "copy" for kind, *_ in self.passes)
        if self.gpu.refusing == "batch" or (self.gpu.refusing == "copy" and copies):
            refused, self.gpu.refusing = self.gpu.refusing, None
            raise RuntimeError(f"the GPU refused the {refused}")
        for kind, first, second, _ in self.passes:
            if kind == "copy":
                self.gpu.copy_surface_to_surface(getattr(first, "surface_id", first), second)
            else:
                first.draw(**second)
        self.batches.append([kernel for kernel, _ in self.recorded])
        self.cpu_ms_through_the_submit = self.THROUGH_THE_SUBMIT_MS
        self.gpu_wait_ms = self.GPU_WAIT_MS
        self.building_ms = self.BUILDING_MS
        self.wire_ms = self.WIRE_MS
        self.parent_decode_ms = self.PARENT_DECODE_MS
        self.binding_resolution_ms = self.BINDING_RESOLUTION_MS
        self.parent_other_ms = self.PARENT_OTHER_MS
        self.sent_ns = self.SENT_NS
        self.returned_ns = self.RETURNED_NS


class GpuStandIn:
    def __init__(self) -> None:
        self.acquired: "list[TextureStandIn]" = []
        self.buffers: "list[GeometryBufferStandIn]" = []
        self.copies: "list[tuple[str, TextureStandIn]]" = []
        self.storage_buffers: "list[StorageBufferStandIn]" = []
        # Each node output pool's size and format, its textures and how many it has handed out.
        self.pools: "dict[str, tuple[tuple[int, int, str], list[TextureStandIn], list[int]]]" = {}
        # A texture format the GPU refuses to allocate once, as when memory runs short, or
        # `"geometry"` for the next geometry buffer, `"index"` for the next index buffer, or
        # `"copy"` for the next copy, `"batch"` for the next batch of draws, a pass list's or a
        # frame program's, or `"pool <format>"` for the next pool texture of that format.
        self.refusing: "str | None" = None
        # Whether a frame is being drawn, while which the engine creates no kernel.
        self.in_a_frame = False
        # Each batch of draws submitted, as the kernels it drew in order.
        self.batches: "list[list[Any]]" = []
        # Each kernel asked for off the frame.
        self.requested: "list[RequestedKernelStandIn]" = []
        # Each frame program, by its name, as a node keeps one per name.
        self.frame_programs: "dict[str, FrameProgramStandIn]" = {}
        # The surface ids of the frames their producers' GPU work has not finished.
        self.frames_still_written: "set[str]" = set()
        # Each pixel buffer acquired, by its surface id.
        self.pixel_buffers: "dict[str, TextureStandIn]" = {}
        # Each list filling textures from pixel buffers, as the textures it copied into.
        self.fills: "list[list[TextureStandIn]]" = []
        self.compute_kernels: "list[RecordingComputeKernel]" = []
        # Whether this GPU traces rays from a dispatch, as many do not.
        self.traces_rays = False
        # Each scene built for rays to be traced through.
        self.traced_scenes: "list[TracedSceneStandIn]" = []

    def pass_list(self) -> "PassListStandIn":
        return PassListStandIn(self)

    def frame_program(self, name: str) -> FrameProgramStandIn:
        if name not in self.frame_programs:
            self.frame_programs[name] = FrameProgramStandIn(self, name, PassListStandIn)
        return self.frame_programs[name]

    def request_graphics_kernel(self, **arguments: Any) -> "RequestedKernelStandIn":
        """A kernel asked for off the frame: pending until a test builds it, as the engine
        builds one later."""
        request = RequestedKernelStandIn(arguments)
        self.requested.append(request)
        return request

    def create_geometry_buffer(
        self, data: "bytes | None", usage: "list[str]", byte_size: "int | None" = None
    ) -> GeometryBufferStandIn:
        if self.refusing == "geometry" or [self.refusing] == usage:
            self.refusing = None
            raise RuntimeError(f"the GPU refused a {usage[0]} geometry buffer")
        assert usage != ["storage"] and not {"storage", "index"} <= set(usage), "as the engine refuses them"
        held = data or b""
        buffer = GeometryBufferStandIn(held.ljust(byte_size or len(held), b"\0"), usage)
        self.buffers.append(buffer)
        return buffer

    def create_compute_kernel(self, **arguments: Any) -> "RecordingComputeKernel":
        if not self.traces_rays and "RayQuery" in arguments["source"]:
            raise RuntimeError("the kernel needs RayQueryKHR, which this GPU does not have")
        if self.in_a_frame:
            raise RuntimeError("`create_compute_kernel` creates a kernel and can't run every frame")
        kernel = RecordingComputeKernel(arguments)
        self.compute_kernels.append(kernel)
        return kernel

    def build_scene_of_triangle_meshes(
        self, vertices: Any, stride: int, meshes: "list[tuple[int, int]]", placed: bytes, *,
        position_offset: int = 0, label: str = "", built_again: "Sequence[int]" = (), boxes: "bytes | None" = None,
    ) -> TracedSceneStandIn:
        assert boxes is None or len(boxes) == 24 * len(meshes), "a box for each mesh"
        assert "acceleration_structure_input" in vertices.usage, "rays are traced through a buffer made for it"
        assert meshes and all(count >= 3 and count % 3 == 0 for _, count in meshes), "whole triangles"
        if self.refusing == "traced scene":
            raise RuntimeError("the GPU has no memory for the scene's structure")
        self.traced_scenes.append(TracedSceneStandIn(vertices, meshes, placed, built_again, boxes))
        return self.traced_scenes[-1]

    def copy_surface_to_surface(self, source_surface_id: str, destination: TextureStandIn) -> None:
        if self.refusing == "copy":
            self.refusing = None
            raise RuntimeError("the GPU refused a copy")
        self.copies.append((source_surface_id, destination))
        destination.copied_from = source_surface_id
        if source_surface_id in self.pixel_buffers:
            source = self.pixel_buffers[source_surface_id]
            if destination.format == "bc7_unorm":
                destination.fill_every_level_with_the_blocks_of(source)
                return
            assert (source.width, source.height, source.format) == (
                destination.width,
                destination.height,
                destination.format,
            ), "a copy converts and scales nothing"
            assert "copy_dst" in destination.usage, "a texture copied into is acquired to be"
            destination.pixels[...] = source.pixels
            destination.writes += 1

    def acquire_pixel_buffer(self, width: int, height: int, pixel_format: str = "bgra") -> TextureStandIn:
        """A host-visible pixel buffer, whose pixels a pass list's copy carries into a texture."""
        if self.refusing == f"pixel buffer {pixel_format}":
            self.refusing = None
            raise RuntimeError(f"the GPU refused a {pixel_format} pixel buffer")
        pixel_buffer = TextureStandIn(width, height, pixel_format, [])
        pixel_buffer.surface_id = f"pixel-buffer-{len(self.pixel_buffers)}"
        self.pixel_buffers[pixel_buffer.surface_id] = pixel_buffer
        return pixel_buffer

    def acquire_storage_buffer(self, shape: "list[int]", dtype: str) -> StorageBufferStandIn:
        buffer = StorageBufferStandIn(shape, dtype)
        self.storage_buffers.append(buffer)
        return buffer

    def acquire_texture(
        self,
        width: int,
        height: int,
        texture_format: str,
        usage: "list[str]",
        mip_level_count: int = 1,
        cube: bool = False,
        copied_into_by_a_frame_program: bool = False,
        stays_in_the_node: bool = False,
        held_by_a_frame_program: bool = False,
    ) -> TextureStandIn:
        if texture_format == self.refusing:
            self.refusing = None
            raise RuntimeError(f"the GPU refused a {texture_format} texture")
        assert not cube or width == height, "a cube's faces are square"
        if copied_into_by_a_frame_program:
            assert mip_level_count == 1 and not cube, "a texture a frame program copies into is flat, of one level"
            shape = (width, height, texture_format, tuple(usage))
            held = sum(
                1
                for each in self.acquired
                if each.copied_into_by_a_frame_program and not each.closed
                and (each.width, each.height, each.format, tuple(each.usage)) == shape
            )
            if held >= TEXTURES_A_FRAME_PROGRAM_COPIES_INTO_ONE_NODE_MAY_HOLD_OF_ONE_SHAPE:
                raise RuntimeError(f"every texture a frame program copies into of {shape} the node may hold is held")
        # The engine holds a node to as many of no mip chain and no cube.
        if mip_level_count == 1 and not cube and not (copied_into_by_a_frame_program or held_by_a_frame_program):
            shape = (width, height, texture_format, tuple(usage))
            held = sum(
                (each.width, each.height, each.format, tuple(each.usage)) == shape
                for each in self.acquired
                if each.mip_level_count == 1 and not each.cube
                and not (each.copied_into_by_a_frame_program or each.held_by_a_frame_program or each.closed)
            )
            if held >= TEXTURES_ONE_NODE_MAY_HOLD_OF_ONE_SHAPE:
                raise RuntimeError(f"every texture of {shape} the node may hold is held")
        texture = TextureStandIn(width, height, texture_format, usage, mip_level_count, cube)
        texture.copied_into_by_a_frame_program = copied_into_by_a_frame_program
        texture.stays_in_the_node = stays_in_the_node
        texture.held_by_a_frame_program = held_by_a_frame_program
        self.acquired.append(texture)
        return texture

    def fill_mip_chain(self, texture: TextureStandIn) -> None:
        assert texture.mip_level_count > 1, "a texture of one level has no chain to fill"
        texture.fills += 1

    def acquire_texture_from_node_output_pool(
        self, pool_key: str, depth: int, width: int, height: int, texture_format: str, usage: "list[str]"
    ) -> TextureStandIn:
        """The pool's textures in turn, oldest first, as the engine rotates through `depth` of
        them; a new size or format replaces them."""
        if self.refusing == f"pool {texture_format}":
            # As when every slot the pool may grow to is held by a reader.
            self.refusing = None
            raise RuntimeError(f"every {texture_format} slot of the pool is held")
        descriptor = (width, height, texture_format)
        if pool_key not in self.pools or self.pools[pool_key][0] != descriptor:
            self.pools[pool_key] = (descriptor, [TextureStandIn(width, height, texture_format, usage) for _ in range(depth)], [0])
        _, textures, handed_out = self.pools[pool_key]
        texture = textures[handed_out[0] % depth]
        handed_out[0] += 1
        return texture


class TracedSceneStandIn:
    """What rays are traced through, keeping the meshes it was built of and each placement."""

    def __init__(self, vertices: Any, meshes: "list[tuple[int, int]]", placed: bytes, built_again: "Sequence[int]", boxes: "bytes | None" = None) -> None:
        self.boxes = boxes
        self.vertices, self.meshes, self.may_be_built_again = vertices, list(meshes), list(built_again)
        # Each build of some of them again: the corners and each mesh with its first corner.
        self.builds: "list[tuple[Any, list[tuple[int, int]]]]" = []
        self.room = len(placed) // 56
        self.placements = [placed]

    def place(self, placed: bytes) -> None:
        assert len(placed) // 56 <= self.room, "no more are placed than it was built with"
        self.placements.append(placed)

    def build_again(self, corners: Any, meshes: "list[tuple[int, int]]") -> None:
        assert "acceleration_structure_input" in corners.usage and meshes
        for mesh, first in meshes:
            assert mesh in self.may_be_built_again, "a mesh the scene was built to build again"
            assert 12 * (first + self.meshes[mesh][1]) <= corners.byte_size, "within its corners"
        self.builds.append((corners, list(meshes)))


class RecordingKernel:
    """A kernel that records each draw, and paints its color target with `painting` when one
    is given, as the GPU draws the pass."""

    def __init__(self, arguments: "dict[str, Any]") -> None:
        self.arguments = arguments
        self.draws: "list[dict[str, Any]]" = []
        self.painting: "float | tuple[float, ...] | None" = None
        # Every binding its shaders declare; the engine reflects only those they read, which a
        # test sets here when it matters.
        sources = arguments.get("vertex_source", "") + arguments.get("fragment_source", "")
        self.binding_names: "list[str]" = list(
            dict.fromkeys(
                [
                    *re.findall(r"\[\[vk::binding\(\d+, 0\)\]\]\s*\w+(?:<[^>]*>)?\s+(\w+)\s*(?:\[[^\]]*\])?\s*;", sources),
                    # A uniform block is bound by its name, as bytes.
                    *re.findall(r"\[\[vk::binding\(\d+, 0\)\]\]\s*cbuffer\s+(\w+)", sources),
                    # A kernel OCIO's shader is drawn by names each sampler it reads.
                    *(arguments.get("samplers") or {}),
                ]
            )
        )

    def draw(self, **arguments: Any) -> None:
        for name in arguments["bindings"]:
            if name not in self.binding_names:
                # As the engine refuses a binding its shaders do not read.
                raise ValueError(f"no binding named {name!r}; these shaders declare {self.binding_names}")
        self.draws.append(arguments)
        copied = arguments["bindings"].get("staged_image", arguments["bindings"].get("written_area_light_table"))
        if copied is not None:
            # An image's copy draws the written image into its chain's first level, and the area
            # lights' table copy draws the written table into the texture it is read through.
            (target,) = arguments["color_targets"]
            target.pixels[: copied.pixels.shape[0], : copied.pixels.shape[1]] = copied.pixels
            target.copied_from = copied.surface_id
        if self.painting is not None:
            (target,) = arguments["color_targets"]
            target.pixels[:] = self.painting


class RequestedKernelStandIn:
    """A kernel asked for off the frame, `pending` until `build` makes it `ready`."""

    def __init__(self, arguments: "dict[str, Any]") -> None:
        assert len(arguments.get("color_attachment_formats", ())) <= MOST_COLOR_TARGETS, "the engine refuses more"
        self.arguments = arguments
        self.state = "pending"
        self.refusal: "str | None" = None
        self._kernel: "RecordingKernel | None" = None

    def build(self) -> "RecordingKernel":
        self.state = "ready"
        self._kernel = RecordingKernel(self.arguments)
        return self._kernel

    def kernel(self) -> "RecordingKernel":
        assert self._kernel is not None, "a kernel is drawn with only once it is built"
        return self._kernel


class RecordingComputeKernel:
    """A compute kernel that records each dispatch."""

    def __init__(self, arguments: "dict[str, Any]") -> None:
        self.arguments = arguments
        self.dispatches: "list[dict[str, Any]]" = []

    def dispatch(self, **arguments: Any) -> None:
        self.dispatches.append(arguments)


class FullGpuStandIn:
    def __init__(self) -> None:
        self.kernels: "list[RecordingKernel]" = []

    def create_graphics_kernel(self, **arguments: Any) -> RecordingKernel:
        kernel = RecordingKernel(arguments)
        self.kernels.append(kernel)
        return kernel


class ContextStandIn:
    def __init__(self) -> None:
        self.gpu_full_access = FullGpuStandIn()
        self.gpu_limited_access = GpuStandIn()
        self.not_ready: "list[str]" = []
        self.ready_reports = 0
        self.time = 0
        self.tick: Any = None
        self.contents_reports: "list[Any]" = []
        self.timings: "list[tuple[str, float]]" = []
        # The blocks timed by name, those under way when each finished, and what each value was reported as.
        self.blocks: "list[tuple[str, tuple[str, ...]]]" = []
        self.under_way: "list[str]" = []
        self.values: "dict[str, list[float]]" = {}
        # A Scene Render's `scene_linear` picture, as each frame writes it.
        self.scene_linear = RecordingOutputPin()
        # Its `video_mask` picture, likewise.
        self.video_mask = RecordingOutputPin()
        # Its `motion` picture, likewise.
        self.motion = RecordingOutputPin()
        # What it hands a node that blurs what is out of focus.
        self.depth_in_focus, self.lens_blur = RecordingOutputPin(), RecordingOutputPin()
        self.depth_shown = RecordingOutputPin()
        # A project holding no project file, so its color config is OCIO's ACES studio config.
        self.project_directory = "/a/project/holding/no/project/file"

    def report_not_ready(self, reason: str, **keywords: Any) -> None:
        del keywords
        self.not_ready.append(reason)

    def report_ready(self) -> None:
        self.ready_reports += 1

    def report_contents(self, rows: Any) -> None:
        self.contents_reports.append(rows)

    def report_timing(self, name: str, milliseconds: float) -> None:
        self.timings.append((name, milliseconds))

    @contextlib.contextmanager
    def timed_block(self, name: str) -> "Iterator[None]":
        """Keep the block, and its time as a timing too, as the graph shows it."""
        self.under_way.append(name)
        began = time.perf_counter()
        try:
            yield
        finally:
            assert self.under_way.pop() == name
            self.blocks.append((name, tuple(self.under_way)))
            self.timings.append((name, (time.perf_counter() - began) * 1000.0))

    def report_a_value(self, name: object, value: float) -> None:
        self.values.setdefault(str(name), []).append(value)

    def keeping_its_blocks(self, function: "Callable[..., Any]") -> "Callable[..., Any]":
        """`function`, its blocks and values kept here while it runs, as the helper process does."""

        def kept(*arguments: Any) -> Any:
            performance.install_helper_process_sink(self)
            self.gpu_limited_access.in_a_frame = True
            try:
                return function(*arguments)
            finally:
                self.gpu_limited_access.in_a_frame = False
                performance.install_helper_process_sink(None)

        return kept


class EditorViewInputs:
    """A Scene Render's view camera and pick, as Studio sets them live, and its editor view."""

    def __init__(self) -> None:
        self.camera = ValueInput(None)
        self.field_of_view = ValueInput(40.0)
        self.width = ValueInput(48)
        self.height = ValueInput(36)
        self.pick_at = ValueInput(None)
        self.view_prim = ValueInput(None)
        self.view_copy = ValueInput(None)
        self.ground_grid = ValueInput(False)
        self.outlines = ValueInput(False)
        self.through_camera = ValueInput(None)
        self.pixels_per_point = ValueInput(1.0)
        self.editor_view = RecordingOutputPin()


def a_scene_render(
    exposure: "float | ValueInput" = 1.0,
    width: "ValueInput | None" = None,
    editor: "EditorViewInputs | None" = None,
    cards: "ValueInput | None" = None,
    material_pictures: "ValueInput | None" = None,
    face_points: "StatesArriving | None" = None,
    camera: "ValueInput | None" = None,
    play_camera_time_samples: "ValueInput | None" = None,
    ambient_occlusion: "ValueInput | None" = None,
    reflections: "ValueInput | None" = None,
    bounced_light: "ValueInput | None" = None,
    ambient_occlusion_shader: "ValueInput | None" = None,
    shadow_shader: "ValueInput | None" = None,
    shadows: "ValueInput | None" = None,
    anti_aliasing: "ValueInput | None" = None,
    drawn_size: "ValueInput | None" = None,
    shading_by_need: "ValueInput | None" = None,
    light_wrap: "ValueInput | None" = None,
    haze: "ValueInput | None" = None,
    haze_color: "ValueInput | None" = None,
    focus_distance: "ValueInput | None" = None,
    shown_through_view: "ValueInput | None" = None,
    traces_rays: bool = False,
    more_cameras: "ValueInput | None" = None,
) -> "tuple[Any, ContextStandIn, StatesArriving, RecordingOutputPin, RecordingOutputPin]":
    ctx, states, render, depth = ContextStandIn(), StatesArriving(), RecordingOutputPin(), RecordingOutputPin()
    editor = editor or EditorViewInputs()
    ctx.gpu_limited_access.traces_rays = traces_rays
    each_frame = SceneRender.__wrapped__(
        scene=states,
        width=width or ValueInput(64),
        height=ValueInput(32),
        exposure=exposure if isinstance(exposure, ValueInput) else ValueInput(exposure),
        camera=camera or ValueInput(""),
        play_camera_time_samples=play_camera_time_samples or ValueInput(False),
        ambient_occlusion=ambient_occlusion or ValueInput(True),
        reflections=reflections or ValueInput(True),
        # Off but where a test is of it, so a frame's passes are the ones each test names.
        bounced_light=bounced_light or ValueInput(False),
        ambient_occlusion_shader=ambient_occlusion_shader or ValueInput(""),
        shadow_shader=shadow_shader or ValueInput(""),
        shadows=shadows or ValueInput(True),
        # The finish and the light wrap are off unless a test turns them on, so a test of
        # another pass sees the color pass's light reach the tone map.
        anti_aliasing=anti_aliasing or ValueInput(False),
        drawn_size=drawn_size or ValueInput(1.0),
        shading_by_need=shading_by_need or ValueInput(False),
        light_wrap=light_wrap or ValueInput(0.0),
        haze=haze or ValueInput(0.0),
        haze_color=haze_color or ValueInput(Color(1.0, 1.0, 1.0)),
        focus_distance=focus_distance or ValueInput(None),
        shown_on_display=ValueInput("sRGB - Display"),
        shown_through_view=shown_through_view or ValueInput("ACES 2.0 - SDR 100 nits (Rec.709)"),
        view_camera=editor.camera,
        view_field_of_view=editor.field_of_view,
        view_width=editor.width,
        view_height=editor.height,
        surfaces_drawn_without=ValueInput("nothing"),
        pick_at=editor.pick_at,
        view_prim=editor.view_prim,
        view_copy=editor.view_copy,
        view_ground_grid=editor.ground_grid,
        view_outlines=editor.outlines,
        view_through_camera=editor.through_camera,
        view_pixels_per_point=editor.pixels_per_point,
        cards=cards or ValueInput([]),
        material_pictures=material_pictures or ValueInput([]),
        more_cameras=more_cameras or ValueInput([]),
        face_points=face_points or StatesArriving(),
        render=render,
        scene_linear=ctx.scene_linear,
        video_mask=ctx.video_mask,
        depth=depth,
        depth_shown=ctx.depth_shown,
        motion=ctx.motion,
        depth_in_focus=ctx.depth_in_focus,
        lens_blur=ctx.lens_blur,
        editor_view=editor.editor_view,
        ctx=ctx,
    )
    return ctx.keeping_its_blocks(each_frame), ctx, states, render, depth


def driving(part: str, *drives: "tuple[str, float | tuple[float, ...]]", placement: Any = None) -> "tuple[AddedObject, ...]":
    """What a Model node adds to the scene to drive `part`: its attributes, and where it is."""
    return (AddedObject("Mover", "", placement, part=part, drives=tuple(("", *each) for each in drives)),)


def the_room(tmp_path: Path) -> Path:
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_WITH_A_FLOOR_USDA)
    return room


def kernel_labeled(ctx: ContextStandIn, label: str) -> RecordingKernel:
    """The kernel the node made under `label`."""
    (kernel,) = [kernel for kernel in ctx.gpu_full_access.kernels if kernel.arguments.get("label") == label]
    return kernel


def matte_kernel(ctx: ContextStandIn) -> RecordingKernel:
    """The kernel drawing the opaque surfaces of a scene, matte: the stand-in GPU builds no surface's
    own shader, so every one of them waits."""
    return kernel_labeled(ctx, "scene-render-matte")


def uploaded(ctx: ContextStandIn, texture_format: str, width: int) -> "list[TextureStandIn]":
    """The textures of `texture_format` and `width` acquired, oldest first."""
    return [
        texture
        for texture in ctx.gpu_limited_access.acquired
        if texture.format == texture_format and texture.width == width
    ]


def geometry(ctx: ContextStandIn, usage: str) -> "list[GeometryBufferStandIn]":
    return [buffer for buffer in ctx.gpu_limited_access.buffers if buffer.usage == [usage]]


def a_camera_at(eye: "tuple[float, float, float]", target: "tuple[float, float, float]") -> Transform:
    """The world transform of a camera at `eye` facing `target` with +Y up, as Studio's orbit
    sets `view_camera`: a Transform multiplying a column, row by row."""
    eye_at, target_at = numpy.array(eye, float), numpy.array(target, float)
    back = (eye_at - target_at) / numpy.linalg.norm(eye_at - target_at)
    right = numpy.cross([0.0, 1.0, 0.0], back)
    right /= numpy.linalg.norm(right)
    up = numpy.cross(back, right)
    world = numpy.identity(4)
    world[:3, 0], world[:3, 1], world[:3, 2], world[:3, 3] = right, up, back, eye_at
    return Transform(tuple(world.flatten().tolist()))


def image_copy_draws(ctx: ContextStandIn) -> "list[dict[str, Any]]":
    """Every draw of a written image into its chain's first level, in order."""
    return [
        draw
        for kernel in ctx.gpu_full_access.kernels
        if kernel.arguments["label"].startswith("scene-render-image-copy")
        for draw in kernel.draws
    ]


def the_bound_images(ctx: ContextStandIn) -> "list[TextureStandIn]":
    """The images the color pass read last, by the index the records name them."""
    color_kernel = ctx.gpu_full_access.kernels[0]
    return color_kernel.draws[-1]["bindings"]["images"]


def drawn_by(draw: "dict[str, Any]") -> "list[int]":
    """The corners `draw` reads through its ranges, each as the vertex it is, in order."""
    ranges = numpy.frombuffer(bytes(draw["index_ranges"].data), dtype="<u4").reshape(-1, 2)
    indices = numpy.frombuffer(bytes(draw["index_buffer"].data), dtype="<u4")
    read = ranges[draw["first_range"] :][: draw["range_count"]].tolist()
    window = (draw.get("first_index", 0), draw.get("first_index", 0) + draw["index_count"])
    assert all(window[0] <= first and first + count <= window[1] for first, count in read), "as the engine asks"
    return [corner for first, count in read for corner in indices[first : first + count].tolist()]
