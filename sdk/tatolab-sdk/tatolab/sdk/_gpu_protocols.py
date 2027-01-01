# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The GPU capabilities and kernels a node is handed.

Each is a `typing.Protocol`: the runtime's native class is the only
implementation, held to it member for member by the wheel's conformance gate.
"""

from __future__ import annotations

from collections.abc import Callable, Mapping, Sequence
from typing import TYPE_CHECKING, Any, Literal, Protocol, TypeVar

from ._gpu_surface_protocols import (
    GpuSurfaceCheckOutLease,
    GpuSurfaceHandle,
    IOSurfaceMachPortExport,
    OpaqueFdAllocationExport,
)
from ._runtime_lend import runtime_backed_protocol

from ._frame_program_protocol import FrameProgram
from ._pass_list_protocol import PassList

if TYPE_CHECKING:
    from ._gpu_kernel_request_protocol import GraphicsKernelRequest
    from .color_info import ColorInfo

_EscalateResult = TypeVar("_EscalateResult")

StorageBufferDtype = Literal["float32", "float16", "uint8", "int32"]


class _GpuContextMembersBothCapabilitiesShare(Protocol):
    """The GPU methods the limited and the full capability both carry."""

    def acquire_pixel_buffer(
        self, width: int, height: int, format: str = "bgra"
    ) -> GpuSurfaceHandle:
        """A host-visible pixel buffer of `width` x `height` in `format`, named by the surface id the engine minted.

        A one-off, held until the handle closes. A node holds at most 16
        one-offs of one width, height and format at once: the 17th raises,
        naming the shape, before anything is allocated, while other shapes and
        other nodes go on acquiring. Past the device's memory budget the call
        raises, naming the heap (on macOS, Metal's working set). Neither
        refusal waits on another holder; the node drops that frame.

        A pass list copying out of it returns without waiting for the copy;
        a write lock on it waits for the GPU to finish reading it, as
        `GpuSurfaceHandle.lock` says.
        """
        ...

    def acquire_texture(
        self,
        width: int,
        height: int,
        format: str,
        usage: list[str],
        mip_level_count: int = 1,
        cube: bool = False,
        depth: int | None = None,
        copied_into_by_a_frame_program: bool = False,
        stays_in_the_node: bool = False,
    ) -> GpuSurfaceHandle:
        """A one-off device texture, named by the surface id the engine minted.

        The id is the whole handle: a kernel dispatch binds it, and a downstream
        node resolves it. `copy_src` and `copy_dst` ride every request, so
        the CPU doors reach the pixels — over the surface's host-visible staging
        on Linux and Windows, through its own IOSurface on macOS — without the caller
        spelling a transfer usage.

        Held until the handle closes. A node holds at most 16
        one-off textures of one width, height, format and usage at once: the
        17th raises, naming the shape, before anything is allocated. A texture
        with a mip chain or a cube's faces is not capped, as it is never
        published: a node holds one for each image it reads. Past the
        device's memory budget the call raises, naming the heap (on macOS,
        Metal's working set). Neither refusal waits on another holder; the node
        drops that frame. A texture published every frame comes from
        `acquire_texture_from_node_output_pool`.

        `mip_level_count` above 1 gives the texture a mip chain, up to the
        full chain halving down to 1x1. A chained texture stays in the engine:
        a draw renders into one of its levels (`color_target_mip_levels`),
        `fill_mip_chain` fills the levels below 0 from level 0, and a kernel
        samples it through a sampler `samplers` chooses, but it has no pixels
        the CPU doors reach and is never published.

        `cube` makes the texture the six square faces of a cube, in the order
        +X, -X, +Y, -Y, +Z, -Z, each with the texture's levels; `width` and
        `height` must match. A cube stays in the engine the same way: a draw
        renders into one face of one level (`color_target_array_layers`), and
        a kernel samples it by direction through a `SamplerCube`.

        `depth` makes the texture a volume of `depth` slices, each `width` x
        `height`, with one mip level, such as a color transform's 3D lookup
        table. A volume stays in the engine the same way: a draw renders into
        one slice (`color_target_array_layers`), and a kernel samples it in
        three dimensions through a `Sampler3D`.

        `copied_into_by_a_frame_program` marks a flat texture of one level a
        frame program's copies write into, such as a frame an input landed for
        a later frame to pick among. Those are counted apart from the node's
        other one-offs: it holds at most 32 of one shape, and the 33rd raises,
        naming the shape. A texture with a mip chain, a cube's faces, a volume
        or a node output pool is refused with the flag.

        `stays_in_the_node` marks a texture this node never publishes, such as
        one its own passes draw into and read. The CPU doors reach its pixels
        as any texture's. On Linux and Windows the engine allocates it without sharing it,
        which spares the memory a GPU driver limits, and a node in another
        process given its id is refused; on macOS it stays over its IOSurface
        like any other texture.
        """
        ...

    def acquire_texture_from_node_output_pool(
        self,
        pool_key: str,
        rotation_depth: int,
        width: int,
        height: int,
        format: str,
        usage: list[str],
    ) -> GpuSurfaceHandle:
        """The texture this frame publishes into, from the node output pool `pool_key`.

        Every call names a new frame, `<slot>#<generation>`, in a slot the pool
        owns; a slot any consumer still holds is skipped, never rewritten. The
        pool rotates through one slot more than the output links' mailbox depths and
        borrow quotas together, or `rotation_depth` slots where that is more, grows while
        consumers hold frames, and at its cap, or growing past the device's memory budget,
        raises by name — the producer drops its own frame rather than wait.
        `NodeOutputTextureRing` is the spelling a node reaches for.
        """
        ...

    def acquire_storage_buffer(
        self,
        shape: Sequence[int],
        dtype: StorageBufferDtype,
    ) -> GpuSurfaceHandle:
        """A tensor storage buffer of `shape` and `dtype`, named by the surface id the engine minted.

        Contiguous row-major, every dimension non-zero. The handle states
        `shape` and `dtype` and no pixel geometry; `torch.from_dlpack` writes it
        on the GPU in place, over the engine's own memory with no staging and
        no copy — `kDLCUDA` on Linux and Windows, `kDLMetal` on macOS, which
        torch imports as `mps` and MLX as an array. On Linux and Windows the writable tensor is handed
        out once every draw of this node still reading the buffer on the GPU
        has completed. Closing the handle (or leaving its `with`
        block) orders torch's writes ahead of every other holder's read, so
        publish the id after it; an MLX write is ordered by the `mx.eval` it
        owes inside the block. A one-off is released at close; a tensor
        published downstream comes from
        `acquire_storage_buffer_from_node_output_pool`.

        A node holds at most 16 one-off tensors of one shape and dtype at once:
        the 17th raises, naming them, before anything is allocated. Past the
        device's memory budget the call raises, naming the heap (on macOS,
        Metal's working set). Neither refusal waits on another holder.
        """
        ...

    def acquire_storage_buffer_from_node_output_pool(
        self,
        pool_key: str,
        rotation_depth: int,
        shape: Sequence[int],
        dtype: StorageBufferDtype,
    ) -> GpuSurfaceHandle:
        """The tensor this frame publishes into, from the node output pool `pool_key`.

        The pool contract `acquire_texture_from_node_output_pool` states:
        a new `<slot>#<generation>` per call, a slot a consumer still holds is
        never rewritten, and at the cap, or growing past the device's memory
        budget, the call raises by name.
        """
        ...

    def convert_surface_into(
        self,
        source_surface_id: str,
        destination_surface: GpuSurfaceHandle,
        color_info: ColorInfo | None = None,
    ) -> None:
        """Convert a YCbCr pixel buffer (`nv12_*` or `yuyv`) into an RGBA texture.

        The destination is an `rgba8_unorm` texture of the source's extent,
        allocated with `"storage_binding"` usage; the conversion scales
        nothing. On Linux and Windows the reverse also holds: an RGBA texture converts
        into a `yuyv` pixel buffer of its extent, tightly packed, which the
        CPU reads once the call returns; `color_info` then names the
        destination's matrix and range. `color_info` names the source's primaries, transfer, matrix
        and range, and an axis left `None` takes the YCbCr default (BT.709,
        limited range). The source's transfer curve is kept. The source is
        read through the plane layout it was registered with, so a padded
        `import_dma_buf` frame converts where it sits. Returns once the
        destination's next reader would see the converted pixels. Another
        source format, a destination of another format, extent or usage, and
        an unknown color name each raise naming the reason.
        """
        ...

    def fill_mip_chain(self, texture: GpuSurfaceHandle) -> None:
        """Fill every level of `texture`'s mip chain below 0 from its level 0.

        Each level is the linearly filtered half of the one above it. Returns
        once the chain's next sampler would see every level. A texture of one
        level, one never written, and a retired frame each raise naming the
        reason.

        A fill is a pass list of one, as `PassList` says: called inside the node's
        per-frame function it belongs to that call's frame, so a frame past the
        project's budget of frames on the GPU raises
        `FrameDroppedAtTheFramesInFlightBudget` and nothing of it is submitted.
        """
        ...

    def copy_surface_to_surface(
        self, source_surface_id: str, destination_surface: GpuSurfaceHandle
    ) -> None:
        """Copy one surface's pixels into another, same format and extent.

        Any backing pair: the engine picks the copy the two need and converts
        nothing. A pixel buffer's `rgba` and a texture's `rgba8_unorm` are one
        format; two textures must match exactly (`rgba8_unorm` is not
        `rgba8_unorm_srgb`). Returns once the destination's next reader would
        see the copied pixels. A format or extent mismatch, a retired frame,
        a destination that cannot take a write-back, and a source and
        destination that are one allocation each raise naming the reason.
        The copy reads the source as it is when the copy runs: hold
        `claim_surface_against_producer_reuse` on a frame whose producer may
        recycle it, so the pixels copied are the ones its id named.

        A copy is a pass list of one, as `PassList` says: called inside the node's
        per-frame function it belongs to that call's frame, so a frame past the
        project's budget of frames on the GPU raises
        `FrameDroppedAtTheFramesInFlightBudget` and nothing of it is submitted.
        """
        ...

    def create_geometry_buffer(
        self, data: bytes | None, usage: Sequence[str], byte_size: int | None = None
    ) -> GeometryBuffer:
        """A buffer a graphics draw pulls vertices or indices from: `byte_size` bytes, or `data`'s length, with `data` at its start and every other byte zero.

        `usage` is some of `vertex` and `index`, the roles a draw binds the buffer in,
        `acceleration_structure_input`, which `build_scene_of_triangle_meshes` reads and a device
        without ray tracing refuses, and `storage`, a storage buffer a kernel reads or writes, beside
        another and never beside `index`; any other is refused. Allowed while a frame runs; it lives
        as long as the returned object does, `write` fills it again, and the engine frees it once no
        draw still reads it. A draw binds only the buffers its own node made.
        """
        ...

    def build_scene_of_triangle_meshes(
        self,
        vertices: GeometryBuffer,
        stride: int,
        meshes: Sequence[tuple[int, int]],
        placed: bytes,
        *,
        position_offset: int = 0,
        label: str = "",
        built_again: Sequence[int] = (),
    ) -> AccelerationStructureHandle:
        """Build the top-level acceleration structure a trace, or a dispatch
        tracing rays inline, binds, over the meshes of a geometry buffer.

        `vertices` was created with `acceleration_structure_input` among its
        usages, and holds corners of `stride` bytes, three to a triangle, each
        with its position, three `float32`s, `position_offset` bytes in. Each of
        `meshes` is a `(first corner, corner count)` of them. `placed` is a
        record of 56 bytes for each mesh placed: its row-major 3×4 transform as
        twelve `float32`s, then its place in `meshes` and its 8-bit mask, each a
        `uint32`. Allowed while a frame runs, and waits for none: what runs
        after it traces the scene built. The scene keeps nothing of `vertices`,
        and its handle's `place` moves its meshes. A pass list's `build_meshes_again`
        builds those `built_again` names again as their corners move.
        """
        ...


@runtime_backed_protocol
class GpuContextLimitedAccess(_GpuContextMembersBothCapabilitiesShare, Protocol):
    """Non-allocating GPU capability, valid for the node's whole life."""

    def resolve_surface(self, surface_id: str) -> GpuSurfaceHandle: ...

    def claim_surface_against_producer_reuse(
        self, surface_id: str
    ) -> GpuSurfaceCheckOutLease:
        """Claim a published surface until the returned lease is dropped.

        The cheap half of `resolve_surface`: it holds the frame still without
        importing its memory, so an object that wants only the pixels it was
        handed to stay put can keep the lease in a field and let its own
        lifetime do the releasing.
        """
        ...

    def surface_can_take_write_back(self, surface_id: str) -> bool:
        """Whether an edit written back into this surface publishes at all.

        The engine's one answer for every write door: a write-back belongs to
        a pooled frame whose allocation is its only backing, or to a
        registered texture that takes a recorded copy in; a frame backed by
        neither answers False. Every texture this node acquired answers
        True — it can take the copy — so False narrows to a pooled frame its
        producer still owns and a foreign registration without transfer usage.
        `writable()` refuses on this answer; `cpu()` hands its array out
        read-only on it.
        """
        ...

    def create_compute_kernel(
        self,
        source: str | None = None,
        spirv: bytes | None = None,
        push_constant_size: int = 0,
        bindings: dict[str, str] | None = None,
        entry_point: str = "main",
        samplers: Mapping[str, Mapping[str, str | int]] | None = None,
    ) -> ComputeKernel:
        """Build a compute kernel from Slang `source`, or from pre-compiled SPIR-V.

        Built in the node's body, or in a computed value's build so the kernel
        is built again when an input the build reads changes; the kernel a
        build replaces is released when the node's scope closes it. The
        engine compiles the source and reflects the shader at construction,
        taking its binding names from it — those names are what `dispatch`
        resolves against. Re-creating an identical kernel is free of
        compilation. Authoring needs no shader toolchain: the compiler is in
        the wheel.

        `source` and `spirv` are alternatives — supply exactly one.
        `entry_point` names the shader's entry function in either.

        `bindings` optionally asserts `{name: kind}` against reflection; each
        kind is one of `acceleration_structure`, `sampled_image`,
        `sampled_texture`, `storage_buffer`, `storage_image`,
        `uniform_buffer`.

        `samplers` chooses, by binding name, how a `sampled_texture` binding
        filters: `{"albedo": {"filter": "linear", "mipmap": "linear",
        "address": "repeat", "anisotropy": 16}}`. `filter` is `linear` or
        `nearest`; `mipmap` is `linear`, `nearest` or `base_level_only`;
        `address` is `clamp_to_edge`, `repeat` or `mirrored_repeat`;
        `anisotropy` is 1 (off), 2, 4, 8 or 16. Each key is optional, the
        defaults being `linear`, `linear`, `clamp_to_edge` and 1. A binding it
        leaves out samples bilinearly from level 0, clamped to the edge.
        Naming a binding that is not a `sampled_texture`, or an anisotropy
        above the device's limit, raises.

        A shader using subgroup operations the device's driver does not serve
        raises here, naming the driver. So does one tracing rays inline, a
        Slang `RayQuery` over a `RaytracingAccelerationStructure`, on a device
        without ray queries, which every macOS device is: a node with another
        way to draw catches the refusal and takes it.
        """
        ...

    def request_graphics_kernel(
        self,
        color_attachment_formats: Sequence[str],
        vertex_source: str | None = None,
        vertex_spirv: bytes | None = None,
        vertex_entry_point: str = "main",
        fragment_source: str | None = None,
        fragment_spirv: bytes | None = None,
        fragment_entry_point: str = "main",
        push_constant_size: int = 0,
        bindings: dict[str, str | tuple[str, Sequence[str]]] | None = None,
        label: str = "",
        topology: str = "triangle_list",
        polygon_mode: str = "fill",
        cull_mode: str = "none",
        front_face: str = "counter_clockwise",
        line_width: float = 1.0,
        color_write_channels: str = "rgba",
        color_blend: Mapping[str, str] | None = None,
        dynamic_state: str = "viewport_scissor",
        vertex_input: Sequence[Mapping[str, Any]] | None = None,
        depth_test: str | None = None,
        depth_write: bool | None = None,
        samplers: Mapping[str, Mapping[str, str | int]] | None = None,
    ) -> GraphicsKernelRequest:
        """Ask for a graphics kernel to be built off the frame, with the
        arguments `GpuContextFullAccess.create_graphics_kernel` takes, and get
        the request back at once.

        For a kernel a node learns it needs only while it runs, such as a
        material a scene brings: allowed in the per-frame function, where
        `create_graphics_kernel` is refused. The engine compiles and builds it
        on a thread of its own, so neither this frame nor any draw waits for
        it. The request's `state` reads `"building"`, then `"ready"`, when
        `kernel()` hands back a kernel that draws as any other, or
        `"refused"`, when `refusal` says why; a frame draws something else
        until then. Asking again with the same arguments hands back the same
        request, so a frame may ask every time it runs.
        """
        ...

    def pass_list(self) -> PassList:
        """Open a scope that records a frame's GPU work as one pass list.

        `kernel.draw()` and `kernel.dispatch()` each send one pass;
        `frame.draw(kernel, ...)`, `frame.dispatch(kernel, ...)`,
        `frame.copy(...)` and `frame.fill_mip_chain(...)` inside
        `with gpu.pass_list() as frame:` record one each, in call order, and
        leaving the scope sends them all as a single request: one round trip
        and one submission for the frame. A later pass reads what an earlier
        one wrote. On Linux and Windows a list returns once the engine's GPU queue has it,
        and every reader of what it writes is ordered after its writes complete, but
        where `PassList` names a wait. Its GPU times arrive with a later list,
        and a frame past the project's budget of frames on the GPU raises
        `FrameDroppedAtTheFramesInFlightBudget`, as `PassList` says.
        """
        ...

    def frame_program(self, name: str) -> FrameProgram:
        """The retained frame program this node keeps under `name`: declared once with
        `with program.declare() as declaration:`, through every builder `pass_list()` has, and
        run each frame with `with program.frame() as frame:`, which hands the engine only the
        values the frame sets, through shared memory, with nothing sent over the node's socket. A
        node keeps one program object per name: asking again answers the same one, on either
        capability.
        """
        ...

    def escalate(
        self, privileged_callback: Callable[[GpuContextFullAccess], _EscalateResult]
    ) -> _EscalateResult:
        """Refuses: the callback's one atomic privileged scope cannot span a
        process boundary. The operations it wrapped are methods on this
        capability and on `ctx.gpu_full_access` — call them directly."""
        ...


@runtime_backed_protocol
class GpuContextFullAccess(_GpuContextMembersBothCapabilitiesShare, Protocol):
    """The privileged GPU capability a full-access hook receives.

    Each method is its own escalate round trip to the parent, which runs the
    privileged work against the engine and answers with a handle.
    """

    def create_graphics_kernel(
        self,
        color_attachment_formats: Sequence[str],
        vertex_source: str | None = None,
        vertex_spirv: bytes | None = None,
        vertex_entry_point: str = "main",
        fragment_source: str | None = None,
        fragment_spirv: bytes | None = None,
        fragment_entry_point: str = "main",
        push_constant_size: int = 0,
        bindings: dict[str, str | tuple[str, Sequence[str]]] | None = None,
        label: str = "",
        topology: str = "triangle_list",
        polygon_mode: str = "fill",
        cull_mode: str = "none",
        front_face: str = "counter_clockwise",
        line_width: float = 1.0,
        color_write_channels: str = "rgba",
        color_blend: Mapping[str, str] | None = None,
        dynamic_state: str = "viewport_scissor",
        vertex_input: Sequence[Mapping[str, Any]] | None = None,
        depth_test: str | None = None,
        depth_write: bool | None = None,
        samplers: Mapping[str, Mapping[str, str | int]] | None = None,
    ) -> GraphicsKernel:
        """Build a graphics kernel from Slang sources, or from pre-compiled SPIR-V.

        Constructed once in `setup()`, drawn per frame in `process()`. The
        engine compiles both stages and reflects them at construction, taking
        its binding names from them — those names are what `draw` resolves
        against. Re-creating an identical kernel is free of compilation.

        One pass list draws a kernel 16 times at most. For more, create the
        same kernel again under another `label`: it is a second kernel, and
        draws as often again.

        Each stage takes `*_source` or `*_spirv`, never both.

        `color_attachment_formats` names one to four color formats, such as
        `["rgba16_float", "rgba8_unorm"]`, one per output of the fragment
        stage in location order; every `draw` names one color target of each.

        `depth_test` is the compare op a fragment's depth must pass against the
        depth target: `less`, `less_or_equal`, `greater`, `greater_or_equal`,
        `equal`, `not_equal`, `always` or `never`. With it every draw names a
        `depth_target`, a texture acquired as `depth32_float` with
        `["depth_attachment"]` usage, and a fragment that passes writes its
        depth unless `depth_write` is false. Without it the kernel draws with
        no depth target, and `depth_write` alone raises.

        `vertex_input` names the vertex buffers every draw binds, one mapping
        per buffer in binding order: `{"stride": 20, "attributes":
        [{"location": 0, "format": "rg32_float", "offset": 0}, …],
        "input_rate": "vertex"}`. `input_rate` is `vertex` (the default) or
        `instance`; each `format` is one of `r32_float`, `rg32_float`,
        `rgb32_float`, `rgba32_float`, their `_uint` and `_sint` forms,
        `rgba8_unorm` or `rgba8_snorm`. Without it the vertex stage fabricates
        its positions from `SV_VulkanVertexID`.

        `bindings` optionally asserts the shape against reflection — `{name:
        kind}`, or `{name: (kind, stages)}` to assert which stages read a
        binding. Each kind is one of `sampled_texture`, `storage_buffer`,
        `storage_image`, `uniform_buffer`; each stage is `vertex` or
        `fragment`.

        `samplers` chooses, by binding name, how a `sampled_texture` binding
        filters: `{"albedo": {"filter": "linear", "mipmap": "linear",
        "address": "repeat", "anisotropy": 16}}`. `filter` is `linear` or
        `nearest`; `mipmap` is `linear`, `nearest` or `base_level_only`;
        `address` is `clamp_to_edge`, `repeat` or `mirrored_repeat`;
        `anisotropy` is 1 (off), 2, 4, 8 or 16. Each key is optional, the
        defaults being `linear`, `linear`, `clamp_to_edge` and 1. A binding it
        leaves out samples bilinearly from level 0, clamped to the edge.
        Naming a binding that is not a `sampled_texture`, or an anisotropy
        above the device's limit, raises.

        `color_blend` is `None` for no blending, or a mapping of any of
        `src_color_factor`, `dst_color_factor`, `color_op`,
        `src_alpha_factor`, `dst_alpha_factor`, `alpha_op` — the rest default
        to source-alpha-over.

        A stage using subgroup operations the device's driver does not serve
        in that stage raises here, naming the driver — MoltenVK serves none in
        the vertex stage.
        """
        ...

    def create_ray_tracing_kernel(
        self,
        stages: Sequence[Mapping[str, Any]],
        groups: Sequence[Mapping[str, Any]],
        max_recursion_depth: int = 1,
        push_constant_size: int = 0,
        bindings: dict[str, str | tuple[str, Sequence[str]]] | None = None,
        label: str = "",
    ) -> RayTracingKernel:
        """Build a ray-tracing kernel from Slang sources, or from pre-compiled SPIR-V.

        `stages` is one mapping per shader module — `{"stage": "ray_gen",
        "source": …}`, where `stage` is one of `ray_gen`, `miss`,
        `closest_hit`, `any_hit`, `intersection`, `callable`, and the module
        itself is `source` or `spirv` with an optional `entry_point`.

        `groups` says how the shader binding table is laid out over them:
        `{"kind": "general", "general_stage": 0}`, `{"kind": "triangles_hit",
        "closest_hit_stage": 2}`, or `{"kind": "procedural_hit",
        "intersection_stage": 3}`. A group names its modules by index into
        `stages`, because two modules can fill the same stage.

        `bindings` takes the same shape `create_graphics_kernel` does, plus the
        `acceleration_structure` kind.

        Ray tracing is a tier a device has or lacks. Without it — every macOS
        device, since MoltenVK exposes no `VK_KHR_ray_tracing_pipeline` — this,
        `build_triangles_blas` and `build_tlas` raise naming the absent tier.
        """
        ...

    def build_triangles_blas(
        self,
        vertices: Sequence[float],
        indices: Sequence[int],
        label: str = "",
    ) -> AccelerationStructureHandle:
        """Build a bottom-level acceleration structure over triangle geometry.

        `vertices` is `[x, y, z, x, y, z, …]` and `indices` is three per
        triangle. The returned handle is what `build_tlas` places in a scene.
        """
        ...

    def build_tlas(
        self,
        instances: Sequence[Mapping[str, Any]],
        label: str = "",
    ) -> AccelerationStructureHandle:
        """Build the top-level acceleration structure a trace binds, and a
        dispatch whose shader traces rays inline.

        Each instance names its `blas` and, optionally, the row-major 3×4
        `transform` that places it (12 floats, identity by default), its 8-bit
        `mask`, its 24-bit `custom_index`, its `sbt_record_offset`, and its
        geometry `flags` — some of `triangle_facing_cull_disable`,
        `triangle_flip_facing`, `force_opaque`, `force_no_opaque`.

        The structure keeps every bottom-level one it references alive.
        """
        ...

    def pass_list(self) -> PassList:
        """Open a scope that records GPU work as one pass list, as
        `GpuContextLimitedAccess.pass_list` does: several dispatches cost one
        round trip and one submission instead of one of each per dispatch.
        Leaving the scope by a raise runs nothing.
        """
        ...

    def frame_program(self, name: str) -> FrameProgram:
        """The retained frame program this node keeps under `name`: declared once with
        `with program.declare() as declaration:`, through every builder `pass_list()` has, and
        run each frame with `with program.frame() as frame:`, which hands the engine only the
        values the frame sets, through shared memory, with nothing sent over the node's socket. A
        node keeps one program object per name: asking again answers the same one, on either
        capability.
        """
        ...

    def export_dma_buf(self, surface: GpuSurfaceHandle) -> tuple[int, int]:
        """Export a DMA-BUF file descriptor for `surface`, as `(fd, byte_size)`.

        Linux only. On macOS it refuses by name, pointing at
        `export_iosurface` — a surface there is an IOSurface, not an fd.

        The caller owns the fd and must close it, or hand it to something that
        takes ownership. The fds arrived over SCM_RIGHTS when the surface was
        checked out, and they are the same ones a host-side export would mint.

        A raw handle carries no ordering of its own, so the export is ordered
        by the engine. A texture's returns once every write submitted to the
        texture has completed, and every later batch writing the texture
        returns only once the GPU has run it. A pixel buffer's returns once
        every pass list of this node copying out of it has completed, and
        every later pass list of this node copying out of it returns only once
        the GPU has run it, until the node lets go of the pixel buffer.

        Refuses by name for:

        - an OPAQUE_FD-flavored texture. Its fd imports through Vulkan or
          CUDA external memory, not as a DMA-BUF; use `export_opaque_fd`.
        - an OPAQUE_FD pixel buffer, which is what a pooled frame is on a
          device without DMA-BUF export; use `export_opaque_fd`.
        - a pooled-texture handle whose memory was never checked out into
          this process. Resolve the surface id first.
        """
        ...

    def export_opaque_fd(self, surface: GpuSurfaceHandle) -> OpaqueFdAllocationExport:
        """Export the OPAQUE_FD memory handle for `surface` — a texture or a
        pixel buffer — for native code that runs its own Vulkan or CUDA
        external-memory import against the allocation.

        Linux only. On macOS it refuses by name, pointing at
        `export_iosurface` — a surface there is an IOSurface, not an fd.

        The caller owns the returned object's fd: a successful foreign import
        adopts it — never close it after one; always close it after a failed
        one. Consume a texture as an image (CUDA maps the mipmapped array;
        Vulkan recreates the image from the carried recipe) — a linear buffer
        mapping over OPTIMAL-tiled memory yields block-linear bytes, never
        pixels. A pixel buffer — what a pooled frame is on a device without
        DMA-BUF export — carries no recipe; its memory is linear and binds
        to a buffer.

        A raw handle names the allocation, never the frame: the surface-id
        lifetime guarantees end at export, and per-frame reach stays with
        surface ids and `as_device_tensor()`. The fd arrived over SCM_RIGHTS
        when the surface was checked out. A texture's or pixel buffer's export
        is ordered as `export_dma_buf`'s is; a pixel buffer's, after the pass
        lists of this node copying out of it.

        Refuses by name for a DMA-BUF-flavored texture or pixel buffer (use
        `export_dma_buf`), and for a pooled-texture handle whose memory was
        never checked out into this process (resolve the surface id first).
        """
        ...

    def export_iosurface(self, surface: GpuSurfaceHandle) -> IOSurfaceMachPortExport:
        """Export a Mach send right to `surface`'s IOSurface, for native code
        that looks the surface up itself — `IOSurfaceLookupFromMachPort`, then
        Metal, CoreVideo, or a Vulkan `VkImportMetalIOSurfaceInfoEXT` import.

        macOS only. On Linux it refuses by name, pointing at `export_dma_buf`
        and `export_opaque_fd` — a surface there is a file-descriptor
        allocation.

        The caller owns the returned object's send right and deallocates it
        with `mach_port_deallocate`. While the right is held the surface
        reads as in use (`IOSurfaceIsInUse`), which pins its pool slot
        exactly as a held fd pins a DMA-BUF on Linux — that is the contract.
        Pixel buffers and textures both export; a texture's carries the image
        recipe the engine created it with.

        A raw handle names the allocation, never the frame: the surface-id
        lifetime guarantees end at export, and per-frame reach stays with
        surface ids and `as_device_tensor()`. Answered without leaving this
        process: the helper already holds the IOSurface from the surface's
        checkout and mints the right itself.
        """
        ...

    def import_dma_buf(
        self,
        fd: int,
        width: int,
        height: int,
        format: str = "bgra",
        byte_size: int | None = None,
        plane_offsets: Sequence[int] | None = None,
        plane_strides: Sequence[int] | None = None,
        drm_format_modifier: int = 0,
    ) -> GpuSurfaceHandle:
        """Adopt a foreign DMA-BUF fd as a surface this graph can resolve.

        The fd crosses to the engine's surface-share service over SCM_RIGHTS —
        the caller keeps ownership and may close it once this returns. The
        returned handle maps the same memory and travels under a freshly minted
        surface id; closing its last holder removes the registration.

        `plane_offsets` and `plane_strides` state, per plane of `format`, the
        byte offset and row pitch inside the `byte_size`-byte allocation — a
        V4L2 `VIDIOC_EXPBUF` frame's NV12 luma and chroma, say — and require
        `byte_size`. Without them a single plane's pitch is `byte_size /
        height` (a tight plane when `byte_size` is omitted) and several planes
        sit tightly packed. Only linear buffers are read:
        `drm_format_modifier` other than `0` (`DRM_FORMAT_MOD_LINEAR`) raises.
        The fd must reference host-mappable linear memory; a device-local
        exporter's fd fails at the Vulkan import.
        """
        ...

    def wait_device_idle(self) -> None: ...

    def escalate(
        self, privileged_callback: Callable[[GpuContextFullAccess], _EscalateResult]
    ) -> _EscalateResult:
        """Refuses: the callback's one atomic privileged scope cannot span a
        process boundary. The operations it wrapped are methods on this
        capability and on `ctx.gpu_limited_access` — call them directly."""
        ...


@runtime_backed_protocol
class ComputeKernel(Protocol):
    """A compute kernel the engine built and holds, dispatched by name.

    Built with `ctx.gpu_limited_access.create_compute_kernel` in the node's body
    or in a computed value's build, dispatched per frame. No kernel handle
    string, fence, timeline or slot number reaches Python — the object is the
    handle. `close()` releases the engine's kernel, and dropping the object
    releases it when nothing closed it.
    """

    @property
    def binding_names(self) -> list[str]:
        """The shader's own names for this kernel's bindings, in slot order."""
        ...

    def close(self) -> None:
        """Release the engine's kernel; its pipeline goes once no other kernel
        built from the same shader holds it. A node's scope closes a kernel a
        build replaced. A dispatch after this raises `ComputeKernelReleased`;
        closing again does nothing."""
        ...

    def dispatch(
        self,
        bindings: dict[str, GpuSurfaceHandle | AccelerationStructureHandle | GeometryBuffer | str],
        group_count: tuple[int, int, int],
        push_constants: bytes | None = None,
    ) -> None:
        """Dispatch, binding each of the shader's declared resources by name.

        Bindings never persist on the kernel, so every dispatch supplies all of
        them: there is no implicit default and no value carried over from the
        previous frame. Supplying an unknown name or omitting a declared one
        raises before anything is submitted. Each binding's kind comes from the
        shader's own reflection, never from the caller. A `storage_buffer`
        binding takes a tensor surface from `acquire_storage_buffer`, and an
        `acceleration_structure` one the handle `build_tlas` returned; a
        `uniform_buffer` binding raises naming its kind. Bind the handle, not
        its id string: the dispatch orders the writes torch took through a
        handle's tensor ahead of the kernel's reads.

        On Linux and Windows it returns once the engine's GPU queue has it, and every
        reader of a texture or tensor it writes is ordered after the write, as
        `PassList` says: `torch.from_dlpack` over a tensor it wrote waits for
        the write before it returns, over a tensor the node acquired or read
        off an input port. A dispatch binding a storage buffer whose
        tensor the node is writing outside the engine returns once its work is
        done, as does, on macOS or on a device that gives a tensor no
        completion timeline, one writing a storage buffer.

        A dispatch is a pass list of one, as `PassList` says: called inside the node's
        per-frame function it belongs to that call's frame, so a frame past the
        project's budget of frames on the GPU raises
        `FrameDroppedAtTheFramesInFlightBudget` and nothing of it is submitted.
        """
        ...


@runtime_backed_protocol
class GraphicsKernel(Protocol):
    """A graphics kernel the engine built and holds, drawn by name.

    Constructed in `setup()` where the capability is Full, drawn per frame in
    `process()`. No kernel handle string, fence, timeline or slot number
    reaches Python — the object is the handle.
    """

    @property
    def binding_names(self) -> list[str]:
        """The shaders' own names for this kernel's bindings, in slot order."""
        ...

    def draw(
        self,
        bindings: dict[
            str,
            GpuSurfaceHandle | GeometryBuffer | Sequence[GpuSurfaceHandle | str] | dict[int, GpuSurfaceHandle | str] | bytes | str,
        ],
        color_targets: Sequence[GpuSurfaceHandle | str],
        extent: tuple[int, int],
        vertex_count: int | None = None,
        instance_count: int = 1,
        first_vertex: int = 0,
        first_instance: int = 0,
        push_constants: bytes | None = None,
        vertex_buffers: Sequence[GeometryBuffer] = (),
        index_buffer: GeometryBuffer | None = None,
        index_type: str = "uint32",
        index_count: int | None = None,
        first_index: int = 0,
        vertex_offset: int = 0,
        depth_target: GpuSurfaceHandle | str | None = None,
        keep: Sequence[GpuSurfaceHandle | str] | None = None,
        color_target_mip_levels: Sequence[int] | None = None,
        color_target_array_layers: Sequence[int] | None = None,
        index_ranges: GeometryBuffer | None = None,
        range_count: int | None = None,
        first_range: int = 0,
        shading_rates: GpuSurfaceHandle | str | None = None,
    ) -> None:
        """Render one offscreen pass, binding each declared resource by name.

        A binding the shaders declare as an array of textures, `Sampler2D
        textures[n]`, takes a list or tuple of 1 to `n` surfaces, one per
        element in order, or a dict of surfaces by the element each fills,
        element 0 among them, so a draw that reads a few of a long array binds
        only those; an element none fills reads element 0's. Every other
        binding takes one surface.

        One color target per entry of the kernel's
        `color_attachment_formats`, in that order and each of that format, at
        least `extent` pixels: the fragment output at location N lands in
        target N. A target starts from transparent black, so a draw paints the
        whole frame it publishes, unless `keep` names it: a kept target is
        drawn over, so several draws build one picture.

        A kernel created with a `depth_test` draws against `depth_target`, at
        least `extent` pixels, which the pass clears first to the far end of
        the test's range: 1.0, or 0.0 for `greater` and `greater_or_equal`.
        Named in `keep`, it is not cleared, so the draw is tested against the
        depth an earlier draw wrote. `keep` naming a surface that is not one of
        this draw's targets raises.
        With an ordering test (`less`, `less_or_equal`, `greater`,
        `greater_or_equal`), `depth_write` on, opaque color and shapes at
        distinct depths, the shape the test keeps at each pixel wins whatever
        order the shapes are drawn in. A kernel created without one takes no
        `depth_target`.

        `color_target_mip_levels` names, one per color target, the mip level
        of a chained target the draw renders into, with `extent` that level's
        size; without it every target is drawn at level 0. The draw leaves the
        chain's other levels as they were.

        `color_target_array_layers` names, one per color target, the face of
        a cube target the draw renders into, 0 to 5 in the order +X, -X, +Y,
        -Y, +Z, -Z, or the slice of a volume target, 0 to its depth less one;
        without it every target is drawn at layer 0. A target not in `keep`
        has only that face or slice cleared, and the draw leaves the others as
        they were.

        `shading_rates` names a texture of how many pixels each shade of the
        draw covers, chosen for each 16 by 16 pixels of it: an `r8_unorm` one
        acquired with `shading_rate` usage, holding at least a texel for each
        such tile, the first at the picture's first pixel. A texel of `n / 255`
        shades once for each block `2 ** (n >> 2)` pixels across and
        `2 ** (n & 3)` down, each 1, 2 or 4, so 0 shades every pixel and 5
        every block of 2 by 2. Its edges and depth stay as sharp as without
        it; what the fragment stage works out is the same over a block. A GPU
        that serves no rates, as Apple's, shades every pixel.

        Bindings never persist on the kernel, so every draw supplies all of
        them. Supplying an unknown name or omitting a declared one raises
        before anything is submitted. Each binding's kind comes from the
        shaders' own reflection, never from the caller. A `storage_buffer`
        binding takes a tensor surface, as `ComputeKernel.dispatch` does. A
        `uniform_buffer` binding, a `cbuffer`, takes the `bytes` it holds, laid
        out as the shaders lay it out (std140 for a `cbuffer`, where a
        `float4x4` is read row by row: `[row][column]` at byte
        `16 * row + 4 * column`), at least as many bytes as that layout spans;
        fewer raises, naming the buffer.

        `vertex_buffers` fills the kernel's `vertex_input`, one geometry buffer
        per binding in order. With an `index_buffer` the draw is indexed: it
        reads `index_count` indices of `index_type` (`uint16` or `uint32`) from
        `first_index`, all of them by default, each offset by `vertex_offset`.
        `index_ranges`, a geometry buffer created with `index` usage, holds ranges
        of those indices, two `uint32` each, the first index and how many, and
        the draw reads only them: `range_count` from `first_range`, all of them
        by default, one after another. So one draw leaves out any part of a
        mesh, such as what a camera does not see, for 8 bytes a part drawn.
        Without an `index_buffer` it reads `vertex_count` vertices from `first_vertex`. A
        draw that would read a vertex, an instance or an index past the end of
        its buffer raises naming it, before anything is submitted.

        A draw is a pass list of one, as `PassList` says: on Linux and Windows it returns
        once the engine's GPU queue has it, every reader of a target is ordered
        after its writes complete, and a frame past the project's budget of
        frames on the GPU raises `FrameDroppedAtTheFramesInFlightBudget`.
        """
        ...


@runtime_backed_protocol
class GeometryBuffer(Protocol):
    """A vertex or index buffer the engine holds, which its node fills again, or a kernel writes."""

    @property
    def byte_size(self) -> int:
        """How many bytes the buffer holds."""
        ...

    @property
    def usage(self) -> list[str]:
        """What the buffer was created to be used as, as `create_geometry_buffer` takes it."""
        ...

    def write(self, data: bytes, offset: int = 0) -> None:
        """Write `data` into the buffer from byte `offset` on, leaving every other byte as it was.

        A draw answered after this returns reads the new bytes; one answered
        before it began reads the old. A write past 1 MiB lands a mebibyte at a
        time, so a draw from another thread answered while it runs can read the
        new bytes of the mebibytes already landed and the old of the rest.
        Allowed while a frame runs. Bytes that do not fit raise, naming the
        buffer's size.
        """
        ...


@runtime_backed_protocol
class RayTracingKernel(Protocol):
    """A ray-tracing kernel the engine built and holds, traced by name.

    Constructed in `setup()` where the capability is Full, traced per frame in
    `process()`. No kernel handle string, fence, timeline or slot number
    reaches Python — the object is the handle.
    """

    @property
    def binding_names(self) -> list[str]:
        """The shaders' own names for this kernel's bindings, in slot order."""
        ...

    def trace(
        self,
        bindings: dict[str, GpuSurfaceHandle | AccelerationStructureHandle | GeometryBuffer | str],
        grid: tuple[int, int, int],
        push_constants: bytes | None = None,
    ) -> None:
        """Trace a `(width, height, depth)` grid of rays.

        An `acceleration_structure` binding takes the handle `build_tlas`
        returned; every other kind takes a surface. Bindings never persist on
        the kernel, so every trace supplies all of them, and an unknown or
        omitted name raises before anything is submitted.

        Returns when the GPU work has retired and the writes are visible.
        """
        ...


@runtime_backed_protocol
class AccelerationStructureHandle(Protocol):
    """An acceleration structure the engine built and holds.

    The object is the handle: a bottom-level structure is placed in a scene by
    `build_tlas`, and the top-level one it returns is what a trace, or a
    dispatch tracing rays inline, binds. No id string reaches Python, and nothing publishes an acceleration structure for
    another node to resolve.

    The engine holds the structure's device memory for as long as this object
    lives, and releases it when the last reference goes away. A scene keeps
    every bottom-level structure it instances alive, so dropping a BLAS a live
    TLAS uses frees nothing until the TLAS goes too.
    """

    @property
    def label(self) -> str:
        """The name this structure was built under, as engine logs show it."""
        ...

    def place(self, placed: bytes) -> None:
        """Have this scene, which `build_scene_of_triangle_meshes` returned,
        hold `placed`, as that call takes it, in place of what it held: no more
        meshes than it was built with. Allowed while a frame runs, and waits
        for none: what ran before it traces the meshes where they were."""
        ...
