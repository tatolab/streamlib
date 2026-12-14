# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The surface of a frame's draws recorded as one GPU submission."""

from __future__ import annotations

from collections.abc import Sequence
from types import TracebackType
from typing import TYPE_CHECKING, Literal, Protocol

from ._gpu_surface_protocols import GpuSurfaceHandle
from ._runtime_lend import runtime_backed_protocol

if TYPE_CHECKING:
    from ._gpu_protocols import GeometryBuffer, GraphicsKernel


@runtime_backed_protocol
class GraphicsBatchGpuTimes(Protocol):
    """How long the GPU spent on one batch of this node's draws, which arrive with a later
    batch's reply, named by the `batch_number` that batch's own reply carried."""

    @property
    def batch_number(self) -> int:
        """The `batch_number` of the batch these times are of."""
        ...

    @property
    def gpu_time_of_each_draw_ms(self) -> list[float] | None:
        """How long the GPU spent on each draw of the batch, in milliseconds, in order: from the
        draw before it, or the batch's start, to this one finishing. `None` when the GPU's queue
        writes no timestamps."""
        ...

    @property
    def gpu_execution_ms(self) -> float | None:
        """The GPU's milliseconds on the batch's whole submission. `None` when the GPU's queue
        writes no timestamps."""
        ...


@runtime_backed_protocol
class GraphicsDrawBatch(Protocol):
    """A frame's draws recorded as one: one request and one submission.

    A frame of four passes drawn one by one pays the round trip and the submission four
    times; inside this scope it pays each once. Leaving the scope normally runs the batch;
    leaving it by a raise runs nothing, because half a frame is not what the author wrote.

    The scope returns once the engine's GPU queue has the batch, not once the GPU has drawn it.
    Every reader of a target is ordered after the batch's writes complete: a later batch or
    kernel on the engine's GPU, a CPU readback, a node in another process, which waits for the
    completion value the frame it reads names or checks the surface out, and native code handed
    a raw handle through `export_dma_buf` or `export_opaque_fd`, whose export waits for the
    texture's writes. A node never waits for its own draws.

    A batch still returns only once the GPU has drawn it when its readers could learn of its
    writes no other way: when it binds a storage buffer another process may import, when it
    copies into a pixel buffer, when it writes a texture another process may import on a device
    that gives it no completion timeline, or when it writes a texture whose memory was handed out
    as a raw handle.

    The batch's own GPU times are not known when it returns: they arrive with a later batch's
    reply, in `gpu_times_of_completed_batches`, named by this batch's `batch_number`.

    Each node may have at most two frames on the GPU. A frame is one call of the node's
    per-frame function, and every batch of one call belongs to it. A batch drawn outside a call,
    in setup or teardown, or on a thread other than the one running the call, belongs to no frame
    and is never dropped. While the project's clock runs on its own, a batch of a new frame past
    the budget is dropped: nothing of it is submitted, and leaving the scope raises
    `FrameDroppedAtTheFramesInFlightBudget`. It is a `BaseException`, as `KeyboardInterrupt` is,
    so an `except Exception` in the frame lets it through; the rest of the call is skipped, the
    frame's outputs are not written, and the runtime counts the drop and logs the first of a run
    of drops without showing the node raising. A node never needs to catch it. While the clock
    runs behind the step barrier, as a stepped clock does, no frame is dropped: the next step is
    held until every node's frames on the GPU are under the budget.

    GPU work still running a minute after its submit, the engine's bound on any wait for GPU
    work (`LONGEST_A_WAIT_ON_A_BATCHS_SUBMISSION`), is taken for a hung GPU. While the
    clock runs on its own, the node's next batch is refused naming the hang and the node is
    failed; one that sends no further batch is failed as it is torn down. Behind the step barrier,
    the project is asked to shut down naming the hang, and the node is failed as it is torn down.
    Until the scope has run, and after a raise, its times are `None`.
    """

    @property
    def batch_number(self) -> int | None:
        """The number this batch is counted under among this node's batches, which the GPU times
        of a later batch name it by; `None` for a batch with nothing to run."""
        ...

    @property
    def gpu_times_of_completed_batches(self) -> list[GraphicsBatchGpuTimes]:
        """The GPU times of this node's earlier batches found complete since the last batch's
        reply that drew, each named by its `batch_number`. A batch whose target another process
        reads without a completion value to wait for is waited on, and names its own times
        here."""
        ...

    @property
    def cpu_ms_through_the_submit(self) -> float | None:
        """The engine's CPU milliseconds on the batch until it handed the recording to the
        queue."""
        ...

    @property
    def gpu_wait_ms(self) -> float | None:
        """The engine's milliseconds waiting on the GPU after handing the batch to the queue:
        next to nothing for a batch answered at its submit, and the GPU's own execution and what
        the queue held ahead of it for a batch that had to be waited on."""
        ...

    @property
    def building_ms(self) -> float | None:
        """The milliseconds the batch took to build, from entering the scope to its request
        leaving for the engine."""
        ...

    @property
    def parent_decode_ms(self) -> float | None:
        """The engine's milliseconds decoding the batch's parsed request into its typed op;
        parsing the request's bytes is in `wire_ms`."""
        ...

    @property
    def binding_resolution_ms(self) -> float | None:
        """The engine's milliseconds resolving the batch's kernels, bindings, geometry,
        attachments and copies before recording it."""
        ...

    @property
    def wire_ms(self) -> float | None:
        """The milliseconds the batch spent on the wire and in hand-offs: its round trip less
        the engine's handling, so both sides' encoding, the socket each way, the engine's parse
        of the bytes, and the hand-offs between threads and waits on the GIL on each side."""
        ...

    @property
    def sent_ns(self) -> int | None:
        """When the batch's request left for the engine, in nanoseconds on the clock
        `monotonic_now_ns()` reads; `None` also for a batch with nothing to run."""
        ...

    @property
    def returned_ns(self) -> int | None:
        """When the batch's reply came back from the engine, on the clock `sent_ns` reads."""
        ...

    @property
    def parent_other_ms(self) -> float | None:
        """The engine's milliseconds on the batch outside its decode, resolution, CPU time
        through the submit and wait on the GPU: dispatching the op and its work after the
        submit."""
        ...

    def __enter__(self) -> GraphicsDrawBatch: ...
    def __exit__(
        self,
        exception_type: type[BaseException] | None = None,
        exception: BaseException | None = None,
        traceback: TracebackType | None = None,
    ) -> Literal[False]: ...
    def copy_before_the_draws(
        self, source: GpuSurfaceHandle | str, destination: GpuSurfaceHandle | str
    ) -> None:
        """Add a copy of `source`'s pixels into `destination`, run ahead of
        every draw of this batch in the same submission, so a draw reads what
        it copied: one format and extent, as `copy_surface_to_surface` makes
        one, a frame's first copies in costing no request of their own. It
        adds no entry to the batch's `gpu_time_of_each_draw_ms`.
        """
        ...

    def copy_after_the_draws(
        self, source: GpuSurfaceHandle | str, destination: GpuSurfaceHandle | str
    ) -> None:
        """Add a copy of `source`'s pixels into `destination`, run after every
        draw of this batch in the same submission: one format and extent, as
        `copy_surface_to_surface` makes one, whose source may be a surface this
        batch's draws write, a frame's last copy out costing no request of its
        own. It adds no entry to the batch's `gpu_time_of_each_draw_ms`.
        """
        ...

    def draw(
        self,
        kernel: GraphicsKernel,
        bindings: dict[str, GpuSurfaceHandle | str | Sequence[GpuSurfaceHandle | str] | bytes],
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
    ) -> None:
        """Add a draw of `kernel` to this batch, taking what `kernel.draw()`
        takes. It is checked here, so a mistake raises at this line rather
        than when the scope closes.

        One kernel may be drawn up to eight times in one batch, each draw with
        its own bindings and push constants; a ninth draw of it raises. A batch
        with any draw the engine refuses is refused whole, before anything is
        submitted.
        """
        ...
