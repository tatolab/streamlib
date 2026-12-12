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
class GraphicsDrawBatch(Protocol):
    """A frame's draws recorded as one: one request, one submission, one stall.

    A frame of four passes drawn one by one pays the round trip, the submission
    and the fence wait four times; inside this scope it pays each once. Leaving
    the scope normally runs the batch; leaving it by a raise runs nothing,
    because half a frame is not what the author wrote. The scope returns when
    the GPU work has retired and every target's pixels are written; until then,
    and after a raise, its times are `None`.
    """

    @property
    def gpu_time_of_each_draw_ms(self) -> list[float] | None:
        """How long the GPU spent on each draw, in milliseconds, in order:
        from the draw before it, or the batch's start, to this one finishing.
        `None` also when the GPU's queue writes no timestamps."""
        ...

    @property
    def cpu_ms_through_the_submit(self) -> float | None:
        """The engine's CPU milliseconds on the batch until it handed the recording to the
        queue."""
        ...

    @property
    def gpu_wait_ms(self) -> float | None:
        """The engine's milliseconds from handing the batch to the queue until the GPU finished
        it: the submit, the GPU's own execution and what the queue held ahead of it."""
        ...

    @property
    def gpu_execution_ms(self) -> float | None:
        """The GPU's milliseconds on the whole submission; `gpu_wait_ms` less this is the time it
        spent queued behind other work and the engine took to wake."""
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
        wait."""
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
        adds no entry to `gpu_time_of_each_draw_ms`.
        """
        ...

    def copy_after_the_draws(
        self, source: GpuSurfaceHandle | str, destination: GpuSurfaceHandle | str
    ) -> None:
        """Add a copy of `source`'s pixels into `destination`, run after every
        draw of this batch in the same submission: one format and extent, as
        `copy_surface_to_surface` makes one, whose source may be a surface this
        batch's draws write, a frame's last copy out costing no request of its
        own. It adds no entry to `gpu_time_of_each_draw_ms`.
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
