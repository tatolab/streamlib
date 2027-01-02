# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The surface of a retained frame program: a frame's GPU work declared once and run each frame
from a delta through shared memory."""

from __future__ import annotations

from collections.abc import Sequence
from types import TracebackType
from typing import TYPE_CHECKING, Literal, Protocol

from ._gpu_surface_protocols import GpuSurfaceHandle
from ._pass_list_protocol import PassListTexture
from ._runtime_lend import runtime_backed_protocol

if TYPE_CHECKING:
    from ._gpu_geometry_protocols import AccelerationStructureHandle, GeometryBuffer
    from ._gpu_protocols import ComputeKernel, GraphicsKernel
    from .array_frame import TensorGpuAttribute
    from .node_output_texture_ring import NodeOutputTextureRing


@runtime_backed_protocol
class FrameProgramValue(Protocol):
    """A value a frame program takes per frame, which each frame may set and which holds what it
    was last set to otherwise: bytes passed where a draw or a dispatch takes push constants or a
    uniform buffer, a draw's counts, a draw's viewport and scissor, or a dispatch's group counts.
    One value may be named by several passes; setting it sets each."""

    @property
    def name(self) -> str:
        """What the declaration named it."""
        ...


@runtime_backed_protocol
class FrameProgramPatchedBytes(Protocol):
    """Bytes a draw takes as a uniform buffer, declared once, with a per-frame value of bytes
    written into them at each of its offsets every frame: passed as a draw's uniform-buffer
    binding, as `FrameProgramDeclaration.patched` makes them."""

    @property
    def value(self) -> FrameProgramValue:
        """The per-frame value of bytes written into them at each of their offsets."""
        ...


@runtime_backed_protocol
class FrameProgramSelector(Protocol):
    """A binding or target of one pass that chooses, each frame, which of its candidates it reads
    or writes: the first until a frame chooses another, and whichever a frame chose last after."""

    @property
    def name(self) -> str:
        """What the declaration named it."""
        ...

    @property
    def candidate_count(self) -> int:
        """How many candidates it chooses among."""
        ...


@runtime_backed_protocol
class FrameProgramExtentRule(Protocol):
    """The extent of a draw's render area that follows the program's: the extent each frame sets,
    each side shifted right by `shift` and at least one pixel."""

    @property
    def shift(self) -> int:
        """The bits each side of the program's extent is shifted right by."""
        ...


@runtime_backed_protocol
class FrameProgramGpuTimes(Protocol):
    """How long the GPU spent on each pass of one frame of a program, which arrive with a later
    frame's answer, named by the frame's `tick`."""

    @property
    def tick(self) -> int:
        """The `tick` of the frame these times are of."""
        ...

    @property
    def gpu_time_of_each_pass(self) -> list[tuple[str, float]]:
        """Each pass the frame ran, as its name and its milliseconds, in the program's order: from
        the pass before it finishing, or the frame starting, to this one finishing. A pass given
        no name is named by its kind and its place among the program's passes of that kind,
        `draw 0 of this program`. The last passes of a frame that ran more than about sixty are
        missing, as many as `passes_without_a_time` counts, so they add up to less than
        `gpu_execution_ms`."""
        ...

    @property
    def passes_without_a_time(self) -> int:
        """How many passes the frame ran whose GPU times are missing from
        `gpu_time_of_each_pass`, because the engine's answer had no room for them."""
        ...

    @property
    def gpu_execution_ms(self) -> float | None:
        """How long the GPU spent on the frame's whole submission, from its first timestamp to
        its last; `None` where the engine timed none."""
        ...


@runtime_backed_protocol
class FrameProgramDeclaration(Protocol):
    """The scope one declaration of a frame program is recorded in: draws, dispatches, copies and
    mip-chain fills, as `PassList` records them, each with what a program adds: the values it
    takes per frame, an enable flag that runs or skips it, selectors its bindings and targets
    choose through, and a render area following the program's extent.

    Leaving the scope normally sends the declaration, which the engine resolves once: kernels,
    bindings, geometry, targets and every texture it holds for the program. A declaration the
    engine refuses, such as one whose per-frame values do not fit a delta's 16 KiB arena, raises
    `FrameProgramRefused` here, naming why, and the program keeps the declaration it had. Leaving
    it by a raise sends nothing.
    """

    def __enter__(self) -> FrameProgramDeclaration: ...
    def __exit__(
        self,
        exception_type: type[BaseException] | None = None,
        exception: BaseException | None = None,
        traceback: TracebackType | None = None,
    ) -> Literal[False]: ...

    def of_the_extent(self, shift: int = 0) -> FrameProgramExtentRule:
        """The rule of a render area that follows the program's extent, each side shifted right
        by `shift`, passed to `draw` as its `extent`."""
        ...

    def per_frame_bytes(self, name: str, initial: bytes) -> FrameProgramValue:
        """Bytes the program takes per frame, holding `initial` until a frame sets them: passed
        as a draw's or a dispatch's `push_constants`, or as a draw's uniform-buffer binding."""
        ...

    def patched(self, data: bytes, value: FrameProgramValue, at: Sequence[int]) -> FrameProgramPatchedBytes:
        """`data`, declared once as a draw's uniform buffer, with `value`, per-frame bytes of this
        declaration, written into it at each of the byte offsets `at` every frame: passed as a
        draw's uniform-buffer binding, so a frame sets those bytes alone and the rest are declared
        once. Raises `ValueError` for no offset, and for one the value would end past `data` at."""
        ...

    def per_frame_draw_counts(self, name: str) -> FrameProgramValue:
        """A draw's counts, taken per frame: passed as a draw's `draw_counts`, holding the counts
        the draw names until a frame sets them."""
        ...

    def per_frame_viewport_scissor(self, name: str) -> FrameProgramValue:
        """A draw's viewport and scissor, taken per frame: passed as the `viewport_scissor` of a
        draw over a fixed extent, holding the whole extent until a frame sets them."""
        ...

    def per_frame_group_count(
        self, name: str, initial: tuple[int, int, int] = (1, 1, 1)
    ) -> FrameProgramValue:
        """A dispatch's group counts, taken per frame: passed as a dispatch's `group_count`,
        holding `initial` until a frame sets them."""
        ...

    def selector(
        self, name: str, candidates: Sequence[GpuSurfaceHandle | PassListTexture | str]
    ) -> FrameProgramSelector:
        """A selector choosing each frame among `candidates`: passed once, as one binding,
        binding element, color target or depth target of one draw or dispatch, which reads or
        writes the first until a frame chooses another."""
        ...

    def when_never_written(
        self,
        previous: PassListTexture,
        clear: Sequence[float] | None = None,
        selector: FrameProgramSelector | None = None,
        reads: GpuSurfaceHandle | PassListTexture | str | None = None,
    ) -> None:
        """What the previous view `previous` of a temporal history reads in a frame no frame
        before wrote it, and in one that resets the history: cleared to `clear`, or, through the
        selector `selector` that names it, that selector's candidate `reads`."""
        ...

    def imported(
        self,
        name: str,
        kind: str,
        format: str,
        usage: Sequence[str] = (),
        shape: Sequence[int] = (),
    ) -> PassListTexture:
        """An imported slot, which a frame fills with `import_frame`: a `"texture"`, a
        `"pixel_buffer"` or a `"storage_buffer"` as `kind` says, of `format`, for a storage buffer
        its element type such as `"float32"`, of at least `usage` for a texture, and of `shape`
        for a storage buffer, whose every frame is a tensor of that shape; passed to passes as a
        texture this declaration names. A `"texture"` that is only sampled or copied from takes a
        pixel buffer's frame of the same pixels too, and a texture's its node did not create to
        be sampled, each through a copy at the head of the frame, and
        a `"pixel_buffer"` takes a texture's a copy may read, so a slot need not know which its
        node hands on. A frame that names none for it imports nothing for it,
        and is refused, naming the pass, where a pass it runs reads it."""
        ...

    def export(self, ring: NodeOutputTextureRing, width: int, height: int) -> PassListTexture:
        """The texture the program exports through `ring`, as `PassList.export` declares it;
        `FrameProgram.exported(ring)` answers the frame its latest frame published."""
        ...

    def export_of_the_extent(self, ring: NodeOutputTextureRing, shift: int = 0) -> PassListTexture:
        """The texture the program exports through `ring`, of the program's extent shifted right
        by `shift`, following it as each frame sets it."""
        ...

    def transient(
        self, name: str, width: int, height: int, format: str, usage: list[str]
    ) -> PassListTexture:
        """A transient, as `PassList.transient` declares it."""
        ...

    def transient_of_the_extent(
        self, name: str, format: str, usage: list[str], shift: int = 0
    ) -> PassListTexture:
        """A transient of the program's extent shifted right by `shift`, following it as each
        frame sets it, without declaring the program again."""
        ...

    def temporal_history(
        self, name: str, width: int, height: int, format: str, usage: list[str]
    ) -> tuple[PassListTexture, PassListTexture]:
        """The two views of a temporal history, `(previous, current)`, as
        `PassList.temporal_history` declares them."""
        ...

    def temporal_history_of_the_extent(
        self, name: str, format: str, usage: list[str], shift: int = 0
    ) -> tuple[PassListTexture, PassListTexture]:
        """The two views of a temporal history of the program's extent shifted right by `shift`,
        following it as each frame sets it."""
        ...

    def copy(
        self,
        source: GpuSurfaceHandle | PassListTexture | str,
        destination: GpuSurfaceHandle | PassListTexture | str,
        name: str | None = None,
        enabled_by: str | None = None,
    ) -> None:
        """A copy, as `PassList.copy` records it, run only in a frame that enables `enabled_by`
        where it names an enable flag."""
        ...

    def fill_mip_chain(
        self,
        texture: GpuSurfaceHandle,
        name: str | None = None,
        enabled_by: str | None = None,
    ) -> None:
        """A mip-chain fill, as `PassList.fill_mip_chain` records it, run only in a frame that
        enables `enabled_by` where it names an enable flag."""
        ...

    def build_meshes_again(
        self,
        structure: AccelerationStructureHandle,
        corners: GeometryBuffer,
        meshes: Sequence[tuple[int, int]],
        stride: int = 12,
        position_offset: int = 0,
        name: str | None = None,
        enabled_by: str | None = None,
    ) -> None:
        """A build of meshes of a scene again, as `PassList.build_meshes_again` records it, run
        only in a frame that enables `enabled_by` where it names an enable flag; the node keeps
        both the scene and the corners for as long as it runs the program."""
        ...

    def dispatch(
        self,
        kernel: ComputeKernel,
        bindings: dict[
            str,
            GpuSurfaceHandle
            | AccelerationStructureHandle
            | GeometryBuffer
            | PassListTexture
            | FrameProgramSelector
            | str,
        ],
        group_count: tuple[int, int, int] | FrameProgramValue,
        push_constants: bytes | FrameProgramValue | None = None,
        name: str | None = None,
        enabled_by: str | None = None,
    ) -> None:
        """A dispatch, as `PassList.dispatch` records it: `push_constants` may be a per-frame
        value of bytes and `group_count` a per-frame value of group counts, and a binding a
        selector; the node keeps an acceleration structure it binds for as long as it runs the
        program; run only in a frame that enables `enabled_by` where it names an enable flag."""
        ...

    def draw(
        self,
        kernel: GraphicsKernel,
        bindings: dict[
            str,
            GpuSurfaceHandle
            | GeometryBuffer
            | PassListTexture
            | FrameProgramSelector
            | FrameProgramValue
            | FrameProgramPatchedBytes
            | str
            | Sequence[GpuSurfaceHandle | PassListTexture | FrameProgramSelector | str]
            | dict[int, GpuSurfaceHandle | PassListTexture | FrameProgramSelector | str]
            | bytes,
        ],
        color_targets: Sequence[GpuSurfaceHandle | PassListTexture | FrameProgramSelector | str],
        extent: tuple[int, int] | FrameProgramExtentRule,
        vertex_count: int | None = None,
        instance_count: int = 1,
        first_vertex: int = 0,
        first_instance: int = 0,
        push_constants: bytes | FrameProgramValue | None = None,
        vertex_buffers: Sequence[GeometryBuffer] | None = None,
        index_buffer: GeometryBuffer | None = None,
        index_type: str = "uint32",
        index_count: int | None = None,
        first_index: int = 0,
        vertex_offset: int = 0,
        depth_target: GpuSurfaceHandle | PassListTexture | FrameProgramSelector | str | None = None,
        keep: (
            Sequence[GpuSurfaceHandle | PassListTexture | FrameProgramSelector | str] | None
        ) = None,
        color_target_mip_levels: Sequence[int] | None = None,
        color_target_array_layers: Sequence[int] | None = None,
        name: str | None = None,
        enabled_by: str | None = None,
        draw_counts: FrameProgramValue | None = None,
        viewport_scissor: FrameProgramValue | None = None,
        index_ranges: GeometryBuffer | None = None,
        range_count: int | None = None,
        first_range: int = 0,
        shading_rates: GpuSurfaceHandle | PassListTexture | str | None = None,
        draws: Sequence[str] | None = None,
    ) -> None:
        """A draw, as `PassList.draw` records it: `extent` may be the rule `of_the_extent`
        answers, `push_constants` and a uniform-buffer binding a per-frame value of bytes, a
        binding, color target or depth target a selector, `draw_counts` a per-frame value of a
        draw's counts and `viewport_scissor` one of a viewport and scissor; run only in a frame
        that enables `enabled_by` where it names an enable flag. `draws` names what the pass
        draws, such as each of its materials, which a recording keeps beside the pass's name, so
        that two recordings compare it where that name changes."""
        ...


@runtime_backed_protocol
class FrameProgramFrame(Protocol):
    """One frame of a frame program. Set its values in the scope; leaving it hands the engine its
    delta through shared memory, with nothing sent over the node's socket, and waits for the
    engine's answer. A value, the extent, an enable flag or a selector's choice the frame does not
    set holds what the frame before left; a history reset and an imported frame hold for this frame
    alone. Leaving it by a raise sends nothing.

    A frame past the project's budget of frames on the GPU, or whose export finds every slot of its
    ring held, raises `FrameDroppedAtTheFramesInFlightBudget`, as a pass list does. A frame the
    engine refuses raises `FrameProgramRefused`, naming the pass, selector, import or resource
    refused; so does a frame of a program a released kernel or surface invalidated, which runs no
    more until it is declared again.
    """

    def __enter__(self) -> FrameProgramFrame: ...
    def __exit__(
        self,
        exception_type: type[BaseException] | None = None,
        exception: BaseException | None = None,
        traceback: TracebackType | None = None,
    ) -> Literal[False]: ...

    def set(self, value: FrameProgramValue, data: bytes) -> None:
        """Set `value`, per-frame bytes, to `data`."""
        ...

    def set_draw_counts(
        self,
        value: FrameProgramValue,
        vertex_count: int | None = None,
        instance_count: int | None = None,
        first_vertex: int | None = None,
        first_instance: int | None = None,
        index_count: int | None = None,
        first_index: int | None = None,
        vertex_offset: int | None = None,
        first_range: int | None = None,
        range_count: int | None = None,
    ) -> None:
        """Set `value`, a draw's counts; a count left `None` holds what it held."""
        ...

    def set_group_count(self, value: FrameProgramValue, group_count: tuple[int, int, int]) -> None:
        """Set `value`, a dispatch's group counts, to `group_count`."""
        ...

    def set_viewport_scissor(
        self,
        value: FrameProgramValue,
        viewport: tuple[float, float, float, float, float, float],
        scissor: tuple[int, int, int, int],
    ) -> None:
        """Set `value`, a draw's viewport and scissor: `viewport` as `(x, y, width, height,
        min_depth, max_depth)` and `scissor` as `(x, y, width, height)`."""
        ...

    def set_extent(self, width: int, height: int) -> None:
        """Set the extent every texture and render area following the program's extent comes to,
        without declaring the program again."""
        ...

    def enable(self, flag: str, enabled: bool = True) -> None:
        """Run the passes the enable flag `flag` names, or skip them."""
        ...

    def choose(
        self,
        selector: FrameProgramSelector,
        candidate: int | GpuSurfaceHandle | PassListTexture | str,
    ) -> None:
        """Have `selector` choose `candidate`: one of its candidates, or its place among them."""
        ...

    def reset_history(self, name: str) -> None:
        """Have the previous view of the temporal history `name` read what it reads when never
        written, this frame."""
        ...

    def import_frame(
        self, imported: PassListTexture, frame: GpuSurfaceHandle | TensorGpuAttribute | str
    ) -> None:
        """Have the imported slot `imported` read `frame` this frame: a pooled frame this node read
        or acquired, or one a message of its own type names, as its surface handle, its surface id,
        or the GPU attribute of a Tensor a read returned. The node holds a frame named by a message
        with `claim_surface_against_producer_reuse`. A frame a node on another rate wrote is read
        once the GPU has finished it, and the slot's frame before it until then, so this frame never
        waits for that node; a node that writes one every tick of the beat is on this one's rate,
        however far behind its frames are read. A slot the frame names no frame for imports nothing,
        and the frame runs where no pass it runs reads the slot: each pass naming it disabled, or
        reading another candidate its selector chooses."""
        ...

    def import_frame_waiting_for_it(
        self, imported: PassListTexture, frame: GpuSurfaceHandle | TensorGpuAttribute | str
    ) -> None:
        """Have the imported slot `imported` read this very `frame` this frame, named as
        `import_frame` takes one: the GPU waits for a node on another rate to finish writing it, and
        draws nothing of this node's until then. For what is of use with no other frame, as a
        picture's own depth or motion."""
        ...

    def surface_id_read_by(self, imported: PassListTexture) -> str | None:
        """The surface id of the frame the imported slot `imported` read, once this frame ran:
        the one `import_frame` named, or the slot's frame before it, while the GPU had yet to
        finish the one named or where its producer had retired it. `None` until the frame ran, and
        for a slot it named no frame for. Raises `RuntimeError` where the engine read a frame no
        frame of this declaration named."""
        ...

    @property
    def tick(self) -> int | None:
        """The program's count of this frame; `None` until it ran."""
        ...

    @property
    def batch_number(self) -> int | None:
        """The number the frame's submission is counted under among this node's; `None` until it
        ran."""
        ...

    @property
    def gpu_times_of_completed_ticks(self) -> list[FrameProgramGpuTimes]:
        """The GPU times of the program's earlier frames found complete since the last answer that
        carried them, each named by its `tick`; empty until the frame ran."""
        ...

    @property
    def cpu_ms_through_the_submit(self) -> float | None:
        """The engine's CPU milliseconds on the frame through its submit, recording included."""
        ...

    @property
    def gpu_wait_ms(self) -> float | None:
        """The engine's milliseconds from just before the frame's submit until it answered."""
        ...

    @property
    def binding_resolution_ms(self) -> float | None:
        """The engine's milliseconds resolving the frame's values and imported frames."""
        ...

    @property
    def building_ms(self) -> float | None:
        """How long the frame took to set, from entering its scope to its delta leaving for the
        engine."""
        ...

    @property
    def wire_ms(self) -> float | None:
        """The delta's round trip less the engine's handling: writing it into shared memory and
        the hand-off each way."""
        ...

    @property
    def parent_decode_ms(self) -> float | None:
        """The engine's milliseconds reading the frame's delta."""
        ...

    @property
    def parent_other_ms(self) -> float | None:
        """The engine's handling of the frame less its read of the delta, resolution, CPU time
        through the submit and wait on the GPU."""
        ...

    @property
    def sent_ns(self) -> int | None:
        """When the frame's delta left for the engine, on the engine's monotonic clock."""
        ...

    @property
    def returned_ns(self) -> int | None:
        """When the engine's answer came back, on the clock `sent_ns` reads."""
        ...

    @property
    def host_waits_on_gpu_work_ms(self) -> float | None:
        """How long the engine blocked on the GPU's work for this node, in milliseconds: in this
        frame, and in everything else the node asked of it since the frame before that ran."""
        ...

    @property
    def host_waits_on_gpu_work_in_the_submission_ms(self) -> float | None:
        """Of `host_waits_on_gpu_work_ms`, how long the engine blocked on this frame's own
        submission, in milliseconds: 0 where it answered the frame at its submit."""
        ...

    @property
    def frames_in_flight(self) -> int | None:
        """How many of the node's frames were on the GPU when the engine answered this one, itself
        among them while it still ran; 0 where none did or the engine could not tell."""
        ...

    @property
    def bytes_of_the_requests_the_engine_read_from_this_helper(self) -> int | None:
        """A diagnostic: of `bytes_the_engine_read_from_this_helper`, the bytes of the requests
        this node waited on an answer to, its log records left out. A frame sends none, so the
        count holds from one frame to the next while the node asks the engine nothing else."""
        ...

    @property
    def bytes_the_engine_read_from_this_helper(self) -> int | None:
        """A diagnostic: the bytes the engine had read from this node, over every socket it reaches
        the engine by, when it answered the frame, counted from the node's start. A frame sends
        none, so the count holds from one frame to the next while the node sends nothing else."""
        ...


@runtime_backed_protocol
class FrameProgram(Protocol):
    """A frame's GPU work declared once and run each frame from a delta. Its passes, their
    resources and every value they read are resolved by the engine as the program is declared, so
    a frame sends only the values it sets, through shared memory.

    `with program.declare() as declaration:` declares it, through every builder `PassList`
    has; `with program.frame() as frame:` runs one frame. Declaring it again sends a new
    declaration, which the next frame runs: a fixed extent that changes is declared again, and an
    extent that follows the program's changes with `frame.set_extent`, with no declaration.
    """

    @property
    def name(self) -> str:
        """The name the engine keeps the program under."""
        ...

    @property
    def epoch(self) -> int | None:
        """The epoch of the declaration the program's frames run; `None` before one was kept."""
        ...

    def declare(self, extent: tuple[int, int] | None = None) -> FrameProgramDeclaration:
        """Open the scope the program is declared in; `extent` is the extent a texture or a render
        area following the program's comes to until a frame sets another, required where one
        follows it."""
        ...

    def frame(self) -> FrameProgramFrame:
        """Open the scope one frame of the program runs in, from the values the frame before
        left; refused before the program is declared."""
        ...

    def exported(self, ring: NodeOutputTextureRing) -> GpuSurfaceHandle:
        """The frame the program's latest frame published for the texture it exports through
        `ring`, to write to an output pin; raises before a frame of the declaration the
        program runs has run, and for a ring it exports nothing through."""
        ...
