# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The surface of a frame's GPU work recorded as one pass list: one GPU submission."""

from __future__ import annotations

from collections.abc import Sequence
from types import TracebackType
from typing import TYPE_CHECKING, Literal, Protocol

from ._gpu_surface_protocols import GpuSurfaceHandle
from ._runtime_lend import runtime_backed_protocol

if TYPE_CHECKING:
    from ._gpu_geometry_protocols import AccelerationStructureHandle, GeometryBuffer
    from ._gpu_protocols import ComputeKernel, GraphicsKernel
    from .node_output_texture_ring import NodeOutputTextureRing


@runtime_backed_protocol
class PassListGpuTimes(Protocol):
    """How long the GPU spent on one pass list of this node, pass by pass and by name, which
    arrive with a later list's reply, named by the `batch_number` that list's own reply
    carried."""

    @property
    def batch_number(self) -> int:
        """The `batch_number` of the list these times are of."""
        ...

    @property
    def gpu_time_of_each_pass(self) -> list[tuple[str, float]] | None:
        """How long the GPU spent on each pass of the list, copies and mip-chain fills among
        them, each as its name and its milliseconds, in order: from the pass before it, or the
        list's start, to this one finishing. A pass given no name is named by its kind and its
        place among the list's passes of that kind, `draw 0 of this batch`. `None` when the GPU's
        queue writes no timestamps."""
        ...

    @property
    def gpu_execution_ms(self) -> float | None:
        """The GPU's milliseconds on the list's whole submission. `None` when the GPU's queue
        writes no timestamps."""
        ...


@runtime_backed_protocol
class PassListTexture(Protocol):
    """A texture one pass list names that the engine holds for it, passed to the list's draws,
    dispatches and copies as a surface handle is: the frame the list exports through a node's
    output ring, which the engine picks as it runs the list, a transient, or one texture of a
    temporal history. It names nothing outside its list."""

    @property
    def width(self) -> int: ...

    @property
    def height(self) -> int: ...

    @property
    def format(self) -> str: ...


@runtime_backed_protocol
class PassList(Protocol):
    """A frame's GPU work recorded as one pass list: draws, dispatches, copies and mip-chain
    fills, in the order they are added, one request and one submission. A later pass reads what
    an earlier one wrote.

    A frame of four passes sent one by one pays the round trip and the submission four times;
    inside this scope it pays each once. Leaving the scope normally runs the list; leaving it by
    a raise runs nothing, because half a frame is not what the author wrote.

    On Linux and Windows a list returns once the engine's GPU queue has it, not once the GPU has
    run it, whether it draws, dispatches, copies or fills a mip chain; on macOS it returns once the
    GPU has written every texture it writes. Every reader of what it writes is ordered after its
    writes complete: a later list or kernel on the engine's GPU, a CPU readback, a node
    in another process, which waits for the completion value the frame it reads names or checks
    the surface out, and native code handed a raw handle through `export_dma_buf` or
    `export_opaque_fd`, whose export waits for the texture's writes. A node never waits for its
    own passes.

    A tensor a list writes is ordered after its writes as well where the device gives it a
    completion timeline, on Linux and Windows: `__dlpack__` over it waits for the list's writes, where the
    node acquired the tensor or read it off an input port, and so does a node in another process
    reading it.

    A list still returns only once the GPU has run it when what it touches could be reached no
    other way in order: when a dispatch of it writes a storage buffer, as a tensor's, on macOS or
    on a device that gives the tensor no completion timeline, since `__dlpack__` reads it as soon
    as the list returns; when a dispatch of it in a retained program's tick writes one, the
    tick's answer naming no value to wait for; on Linux and Windows, when a dispatch of it binds, to read
    or write, a storage buffer whose tensor the node is writing outside the engine; when a draw of it binds a
    storage buffer another process may import that its shaders do not declare never written, or,
    on macOS, reads one at all; when it copies into a pixel buffer, whose memory the CPU reads
    without waiting on the GPU; when it writes a texture another process may import on a device
    that gives it no completion timeline; or when it writes a texture whose memory was handed out
    as a raw handle. A list copying out of a pixel buffer returns at its submit: a write lock on
    the pixel buffer waits for the GPU's read instead, as `GpuSurfaceHandle.lock` says, but a
    write through a raw handle the pixel buffer was exported as waits for nothing.

    The list's own GPU times are not known when it returns: they arrive, pass by pass and by
    name, with a later list's reply, in `gpu_times_of_completed_batches`, named by this list's
    `batch_number`.

    Each node may have at most two frames on the GPU. A frame is one call of the node's
    per-frame function, and every list of one call belongs to it. A list recorded outside a
    call, in setup or teardown, or on a thread other than the one running the call, belongs to no
    frame and is never dropped. While the project's clock runs on its own, a list of a new frame
    past the budget is dropped: nothing of it is submitted, and leaving the scope raises
    `FrameDroppedAtTheFramesInFlightBudget`. It is a `BaseException`, as `KeyboardInterrupt` is,
    so an `except Exception` in the frame lets it through; the rest of the call is skipped, the
    frame's outputs are not written, and the runtime counts the drop and logs the first of a run
    of drops without showing the node raising. A node never needs to catch it. While the clock
    runs behind the step barrier, as a stepped clock does, no frame is dropped: the next step is
    held until every node's frames on the GPU are under the budget.

    GPU work still running a minute after its submit, the engine's bound on any wait for GPU
    work (`LONGEST_A_WAIT_ON_A_BATCHS_SUBMISSION`), is taken for a hung GPU. While the
    clock runs on its own, the node's next list is refused naming the hang and the node is
    failed; one that sends no further list is failed as it is torn down. Behind the step barrier,
    the project is asked to shut down naming the hang, and the node is failed as it is torn down.
    Until the scope has run, and after a raise, its times are `None`.
    """

    @property
    def batch_number(self) -> int | None:
        """The number this list is counted under among this node's lists, which the GPU times of
        a later list name it by; `None` for a list with nothing to run."""
        ...

    @property
    def gpu_times_of_completed_batches(self) -> list[PassListGpuTimes]:
        """The GPU times of this node's earlier lists found complete since the last list's reply
        that carried them, each named by its `batch_number`. A list answered once its work is
        done names its own times here."""
        ...

    @property
    def cpu_ms_through_the_submit(self) -> float | None:
        """The engine's CPU milliseconds on the list until it handed the recording to the
        queue."""
        ...

    @property
    def gpu_wait_ms(self) -> float | None:
        """The engine's milliseconds waiting on the GPU after handing the list to the queue:
        next to nothing for a list answered at its submit, and the GPU's own execution and what
        the queue held ahead of it for a list that had to be waited on."""
        ...

    @property
    def building_ms(self) -> float | None:
        """The milliseconds the list took to build, from entering the scope to its request
        leaving for the engine."""
        ...

    @property
    def parent_decode_ms(self) -> float | None:
        """The engine's milliseconds decoding the list's parsed request into its typed op;
        parsing the request's bytes is in `wire_ms`."""
        ...

    @property
    def binding_resolution_ms(self) -> float | None:
        """The engine's milliseconds resolving the list's kernels, bindings, geometry,
        attachments and copies before recording it."""
        ...

    @property
    def wire_ms(self) -> float | None:
        """The milliseconds the list spent on the wire and in hand-offs: its round trip less
        the engine's handling, so both sides' encoding, the socket each way, the engine's parse
        of the bytes, and the hand-offs between threads and waits on the GIL on each side."""
        ...

    @property
    def sent_ns(self) -> int | None:
        """When the list's request left for the engine, in nanoseconds on the clock
        `monotonic_now_ns()` reads; `None` also for a list with nothing to run."""
        ...

    @property
    def returned_ns(self) -> int | None:
        """When the list's reply came back from the engine, on the clock `sent_ns` reads."""
        ...

    @property
    def parent_other_ms(self) -> float | None:
        """The engine's milliseconds on the list outside its decode, resolution, CPU time
        through the submit and wait on the GPU: dispatching the op and its work after the
        submit."""
        ...

    def export(self, ring: NodeOutputTextureRing, width: int, height: int) -> PassListTexture:
        """The texture this list exports through `ring`, a node's output ring, of `width` by
        `height` in the ring's format and usage, named in the list's passes as a surface handle
        is. The engine picks the ring's slot as it runs the list, as the ring's
        `next_texture_for_this_frame` would, and `exported(ring)` answers the frame it published
        once the scope is left, for the node to write to its output pin. A list whose ring finds
        every slot held by a consumer is dropped, as a frame past the project's budget is."""
        ...

    def transient(self, name: str, width: int, height: int, format: str, usage: list[str]) -> PassListTexture:
        """A texture the engine holds for this node's lists under `name`, which a pass of a list
        writes and a later pass of it reads: allocated the first frame that names it, kept while
        its extent, format and usage hold, and allocated again when one changes. Two names are
        two textures."""
        ...

    def temporal_history(
        self, name: str, width: int, height: int, format: str, usage: list[str]
    ) -> tuple[PassListTexture, PassListTexture]:
        """The two textures of the temporal history the engine holds for this node's lists under
        `name`, as `(previous, current)`: this frame writes `current` and reads `previous`, which
        the frame before wrote and the first frame finds holding nothing. They flip once a list
        naming them is submitted."""
        ...

    def exported(self, ring: NodeOutputTextureRing) -> GpuSurfaceHandle:
        """The frame this list published for the texture it exported through `ring`, to write to
        an output pin; raises before the list has run, and for a ring it exported nothing
        through."""
        ...

    def __enter__(self) -> PassList: ...
    def __exit__(
        self,
        exception_type: type[BaseException] | None = None,
        exception: BaseException | None = None,
        traceback: TracebackType | None = None,
    ) -> Literal[False]: ...
    def copy(
        self,
        source: GpuSurfaceHandle | PassListTexture | str,
        destination: GpuSurfaceHandle | PassListTexture | str,
        name: str | None = None,
    ) -> None:
        """Add a copy of `source`'s pixels into `destination` to this list, run after every pass
        added before it and before every pass added after: one format and extent, converting and
        scaling nothing, whose source may be a surface an earlier pass of the list writes. `name`
        is what the copy reports its GPU time under.

        A block-compressed texture is copied as a picture of its blocks, a pixel each in a
        `rgba32_float` pixel buffer: the blocks of every mip level, each level's straight after the
        one before's, in rows as wide as the first level has blocks across, the last row filled
        out."""
        ...

    def fill_mip_chain(self, texture: GpuSurfaceHandle, name: str | None = None) -> None:
        """Add the fill of `texture`'s mip chain to this list: every level below level 0 filled
        from level 0, after every pass added before it, so a draw into level 0 earlier in the
        list is what the chain is filled from. `name` is what the fill reports its GPU time
        under."""
        ...

    def build_meshes_again(
        self,
        structure: AccelerationStructureHandle,
        corners: GeometryBuffer,
        meshes: Sequence[tuple[int, int]],
        stride: int = 12,
        position_offset: int = 0,
        name: str | None = None,
    ) -> None:
        """Add the build of meshes of a scene again to this list, over corners a pass before it
        may have written: the rays every pass after it traces find them as they now are, placed
        where `place` left them.

        `structure` is what `build_scene_of_triangle_meshes` returned, and each of `meshes` a
        `(mesh, first corner)`: one of those its `built_again` named, and where in `corners` it
        now starts, with as many corners as the scene was built with. `corners` was created with
        `acceleration_structure_input` among its usages, and holds corners of `stride` bytes, each
        with its position, three `float32`s, `position_offset` bytes in. `name` is what the build
        reports its GPU time under."""
        ...

    def dispatch(
        self,
        kernel: ComputeKernel,
        bindings: dict[
            str,
            GpuSurfaceHandle | AccelerationStructureHandle | GeometryBuffer | PassListTexture | str,
        ],
        group_count: tuple[int, int, int],
        push_constants: bytes | None = None,
        name: str | None = None,
    ) -> None:
        """Add a dispatch of `kernel` to this list, taking what `kernel.dispatch()` takes. It is
        checked here, so a binding the shader does not declare or a wrong push-constant size
        raises at this line rather than when the scope closes. A kernel runs in at most two
        dispatches of one list. `name` is what the dispatch reports its GPU time under."""
        ...

    def draw(
        self,
        kernel: GraphicsKernel,
        bindings: dict[
            str,
            GpuSurfaceHandle
            | GeometryBuffer
            | PassListTexture
            | str
            | Sequence[GpuSurfaceHandle | PassListTexture | str]
            | dict[int, GpuSurfaceHandle | PassListTexture | str]
            | bytes,
        ],
        color_targets: Sequence[GpuSurfaceHandle | PassListTexture | str],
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
        depth_target: GpuSurfaceHandle | PassListTexture | str | None = None,
        keep: Sequence[GpuSurfaceHandle | PassListTexture | str] | None = None,
        color_target_mip_levels: Sequence[int] | None = None,
        color_target_array_layers: Sequence[int] | None = None,
        index_ranges: GeometryBuffer | None = None,
        range_count: int | None = None,
        first_range: int = 0,
        shading_rates: GpuSurfaceHandle | PassListTexture | str | None = None,
        name: str | None = None,
    ) -> None:
        """Add a draw of `kernel` to this list, taking what `kernel.draw()`
        takes. It is checked here, so a mistake raises at this line rather
        than when the scope closes. `name` is what the draw reports its GPU
        time under.

        One kernel may be drawn up to sixteen times in one list, each draw with
        its own bindings and push constants; a seventeenth draw of it raises. A list
        with any pass the engine refuses is refused whole, before anything is
        submitted.
        """
        ...
