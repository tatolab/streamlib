# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A frame program as the engine keeps one, standing in for it in a Scene Render node's tests:
declared once, and run each frame from the values that frame sets.

As the engine does, it holds each texture a declaration names under that name, allocated the
first time a frame needs it and again when its shape changes, in the order the declaration
declared them, and lets go of every name a new declaration no longer names at that declaration's
first frame. A frame whose texture it cannot hold raises, naming the texture; where it held that
texture at another shape, as at a resize, it lets go of what that frame allocated too. A frame
runs its copies and draws in order, skipping those whose flag is off, as one batch, whose GPU
times arrive with the next frame's answer; each import reads the frame that frame names, or where
its GPU still writes that one, the frame the import read before or awaited since; and a
frame that runs a pass reading an import it names no frame for is refused, running nothing. While
its GPU refuses declarations, each declaration sent is refused, and the program keeps the one it
had; one raising for a bug in what the node declares raises a `ValueError`."""

from __future__ import annotations

from types import SimpleNamespace
from typing import Any

from tatolab.sdk import FrameProgramRefused


#: What the engine refuses a declaration for whose per-frame values pass a delta's arena.
ARENA_OVERFLOW = (
    "the per-frame uniform buffer `values` of pass `lit` (pass 0), 20480 bytes at byte 0, ends at "
    "byte 20480, past the 16384 bytes of a delta's arena"
)


class FrameDroppedStandIn(BaseException):
    """As the runtime's `FrameDroppedAtTheFramesInFlightBudget`, which is no `Exception`."""


class _Held:
    """What a declaration names: a transient, a temporal history or an export."""

    def __init__(self, kind: str, name: str, texture_format: str, usage: "list[str]", shift: int, ring: Any = None,
                 fixed: "tuple[int, int] | None" = None) -> None:
        self.kind, self.name, self.texture_format, self.usage, self.shift, self.ring = (
            kind, name, texture_format, list(usage), shift, ring
        )
        #: The size it was declared at, where it does not follow the program's extent.
        self.fixed = fixed

    def size_at(self, extent: "tuple[int, int]") -> "tuple[int, int]":
        return self.fixed or (max(extent[0] >> self.shift, 1), max(extent[1] >> self.shift, 1))


class _View:
    """A view of a temporal history the declaration made."""

    def __init__(self, held: _Held, view: str) -> None:
        self.held, self.view = held, view


class _Value:
    def __init__(self, name: str, data: Any) -> None:
        self.name, self.data = name, data


class _Patched:
    """Bytes declared once with a per-frame value written into them at offsets."""

    def __init__(self, data: bytes, value: _Value, at: "list[int]") -> None:
        self.data, self.value, self.at = data, value, list(at)


class _Selector:
    def __init__(self, name: str, candidates: "list[Any]") -> None:
        self.name, self.candidates = name, list(candidates)


class _Import:
    """An imported slot the declaration made."""

    def __init__(
        self, name: str, kind: str, texture_format: str, usage: "list[str]", shape: "list[int]"
    ) -> None:
        self.name, self.kind, self.texture_format, self.usage = name, kind, texture_format, list(usage)
        self.shape = list(shape)


class _ExtentRule:
    def __init__(self, shift: int) -> None:
        self.shift = shift


class DeclarationStandIn:
    def __init__(self, program: "FrameProgramStandIn", extent: "tuple[int, int] | None") -> None:
        self.program, self.extent = program, extent
        self.held: "list[_Held]" = []
        self.entries: "list[tuple[str, Any, dict[str, Any], str | None, str | None]]" = []
        self.values: "list[_Value]" = []
        self.selectors: "list[_Selector]" = []
        self.imports: "list[_Import]" = []

    def __enter__(self) -> "DeclarationStandIn":
        return self

    def __exit__(self, exception_type: Any, *rest: Any) -> None:
        if exception_type is None:
            self.program.declared(self)

    def _hold(self, held: _Held) -> _Held:
        self.held.append(held)
        return held

    def transient_of_the_extent(self, name: str, texture_format: str, usage: "list[str]", shift: int = 0) -> _Held:
        return self._hold(_Held("transient", name, texture_format, usage, shift))

    def temporal_history_of_the_extent(
        self, name: str, texture_format: str, usage: "list[str]", shift: int = 0
    ) -> "tuple[_View, _View]":
        held = self._hold(_Held("history", name, texture_format, usage, shift))
        return _View(held, "previous"), _View(held, "current")

    def export_of_the_extent(self, ring: Any, shift: int = 0) -> _Held:
        return self._hold(_Held("export", ring.output_pool_key, ring.texture_format, ring.texture_usage, shift, ring))

    def transient(self, name: str, width: int, height: int, texture_format: str, usage: "list[str]") -> _Held:
        return self._hold(_Held("transient", name, texture_format, usage, 0, fixed=(width, height)))

    def temporal_history(
        self, name: str, width: int, height: int, texture_format: str, usage: "list[str]"
    ) -> "tuple[_View, _View]":
        held = self._hold(_Held("history", name, texture_format, usage, 0, fixed=(width, height)))
        return _View(held, "previous"), _View(held, "current")

    def export(self, ring: Any, width: int, height: int) -> _Held:
        return self._hold(
            _Held("export", ring.output_pool_key, ring.texture_format, ring.texture_usage, 0, ring, (width, height))
        )

    def imported(
        self, name: str, kind: str, texture_format: str, usage: "list[str]", shape: "list[int] | None" = None
    ) -> _Import:
        assert all(each.name != name for each in self.imports), "each import is named once"
        assert (kind == "storage_buffer") == bool(shape), "a shape is named by a storage buffer alone"
        imported = _Import(name, kind, texture_format, usage, shape or [])
        self.imports.append(imported)
        return imported

    def of_the_extent(self, shift: int = 0) -> _ExtentRule:
        return _ExtentRule(shift)

    def per_frame_bytes(self, name: str, initial: bytes) -> _Value:
        value = _Value(name, initial)
        self.values.append(value)
        return value

    def patched(self, data: bytes, value: _Value, at: "list[int]") -> _Patched:
        assert value in self.values and value.data is not None, "a value of bytes this declaration declares"
        assert at and all(offset + len(value.data) <= len(data) for offset in at), (
            f"the value fits {len(data)} bytes at {at}"
        )
        return _Patched(data, value, at)

    def per_frame_draw_counts(self, name: str) -> _Value:
        value = _Value(name, None)
        self.values.append(value)
        return value

    def selector(self, name: str, candidates: "list[Any]") -> _Selector:
        selector = _Selector(name, candidates)
        self.selectors.append(selector)
        return selector

    def copy(self, source: Any, destination: Any, name: "str | None" = None, enabled_by: "str | None" = None) -> None:
        self.entries.append(("copy", None, {"source": source, "destination": destination}, name, enabled_by))

    def per_frame_group_count(self, name: str, initial: "tuple[int, int, int]") -> _Value:
        value = _Value(name, tuple(initial))
        self.values.append(value)
        return value

    def dispatch(
        self,
        kernel: Any,
        bindings: "dict[str, Any]",
        group_count: Any,
        push_constants: Any = None,
        name: "str | None" = None,
        enabled_by: "str | None" = None,
    ) -> None:
        arguments = {"bindings": bindings, "group_count": group_count, "push_constants": push_constants}
        self.entries.append(("dispatch", kernel, arguments, name, enabled_by))

    def build_meshes_again(
        self, structure: Any, corners: Any, meshes: "list[tuple[int, int]]", name: "str | None" = None,
        enabled_by: "str | None" = None,
    ) -> None:
        arguments = {"corners": corners, "meshes": meshes}
        self.entries.append(("build_meshes_again", structure, arguments, name, enabled_by))

    def draw(self, kernel: Any, name: "str | None" = None, enabled_by: "str | None" = None, **arguments: Any) -> None:
        self.entries.append(("draw", kernel, arguments, name, enabled_by))


class FrameStandIn:
    """One frame of a program: what it sets, and once it ran, what the engine answered."""

    def __init__(self, program: "FrameProgramStandIn") -> None:
        self.program = program
        self.extent: "tuple[int, int] | None" = None
        self.values: "dict[int, Any]" = {}
        self.choices: "dict[int, int]" = {}
        self.flags: "dict[str, bool]" = {}
        self.imported: "dict[int, str]" = {}
        self.read_by_import: "dict[int, str]" = {}
        self.tick: "int | None" = None
        self.batch_number: "int | None" = None
        self.gpu_times_of_completed_ticks: "list[SimpleNamespace]" = []
        self.cpu_ms_through_the_submit: "float | None" = None
        self.gpu_wait_ms: "float | None" = None
        self.binding_resolution_ms: "float | None" = None
        self.building_ms: "float | None" = None
        self.wire_ms: "float | None" = None
        self.parent_decode_ms: "float | None" = None
        self.parent_other_ms: "float | None" = None
        self.sent_ns: "int | None" = None
        self.returned_ns: "int | None" = None
        self.bytes_the_engine_read_from_this_helper: "int | None" = None
        self.bytes_of_the_requests_the_engine_read_from_this_helper: "int | None" = None
        self.host_waits_on_gpu_work_ms: "float | None" = None
        self.host_waits_on_gpu_work_in_the_submission_ms: "float | None" = None
        self.frames_in_flight: "int | None" = None

    def __enter__(self) -> "FrameStandIn":
        return self

    def __exit__(self, exception_type: Any, *rest: Any) -> None:
        if exception_type is None:
            self.program.ran(self)

    def set_extent(self, width: int, height: int) -> None:
        self.extent = (width, height)

    def set(self, value: _Value, data: bytes) -> None:
        assert len(data) == len(value.data), "a value is set at its own size"
        self.values[id(value)] = data

    def set_group_count(self, value: _Value, count: "tuple[int, int, int]") -> None:
        self.values[id(value)] = tuple(count)

    def set_draw_counts(self, value: _Value, **counts: Any) -> None:
        self.values[id(value)] = {name: number for name, number in counts.items() if number is not None}

    def choose(self, selector: _Selector, candidate: int) -> None:
        assert 0 <= candidate < len(selector.candidates)
        self.choices[id(selector)] = candidate

    def enable(self, flag: str, enabled: bool = True) -> None:
        self.flags[flag] = enabled

    def import_frame(self, imported: _Import, frame: Any) -> None:
        self.imported[id(imported)] = getattr(frame, "surface_id", frame)

    def surface_id_read_by(self, imported: _Import) -> "str | None":
        return self.read_by_import.get(id(imported))


class FrameProgramStandIn:
    def __init__(self, gpu: Any, name: str, pass_list_times: Any) -> None:
        self.gpu, self.name, self.times = gpu, name, pass_list_times
        self.declaration: "DeclarationStandIn | None" = None
        self.installed: "DeclarationStandIn | None" = None
        # Each value, choice and flag as the frames before left it, the extent, and every
        # texture held by its name: its shape, and its textures, a history's current first.
        self.values: "dict[int, Any]" = {}
        self.choices: "dict[int, int]" = {}
        self.flags: "dict[str, bool]" = {}
        self.extent: "tuple[int, int] | None" = None
        self.held: "dict[str, tuple[tuple[Any, ...], list[Any]]]" = {}
        self.exported_frames: "dict[str, Any]" = {}
        # What each import read last, and the frame it awaits, while consecutive frames name one.
        self.leased: "dict[int, tuple[str, str | None]]" = {}
        self.ticks = 0
        self.times_no_answer_carried: "list[SimpleNamespace]" = []
        self.declarations: "list[DeclarationStandIn]" = []
        # Every declaration sent, those refused counted too.
        self.declarations_sent = 0

    @property
    def epoch(self) -> "int | None":
        """As the engine numbers them: 1 for the first declaration, one more for each after."""
        return len(self.declarations) or None

    def declare(self, extent: "tuple[int, int] | None" = None) -> DeclarationStandIn:
        return DeclarationStandIn(self, extent)

    def declared(self, declaration: DeclarationStandIn) -> None:
        self.declarations_sent += 1
        if self.gpu.refusing == "declaration":
            raise self._refused(ARENA_OVERFLOW)
        if self.gpu.refusing == "declaration with a bug":
            raise ValueError("a bug in what the node declares")
        self.declaration = declaration
        self.declarations.append(declaration)
        self.values = {id(value): value.data for value in declaration.values}
        self.choices, self.flags = {}, {}
        # As the engine does, a declaration answers no frame exported until a frame of it runs.
        self.exported_frames = {}
        self.leased = {}
        if declaration.extent is not None:
            self.extent = declaration.extent

    def frame(self) -> FrameStandIn:
        assert self.declaration is not None, "a program runs a frame once declared"
        return FrameStandIn(self)

    def exported(self, ring: Any) -> Any:
        if ring.output_pool_key not in self.exported_frames:
            raise RuntimeError(f"frame program {self.name!r} exported nothing through {ring.output_pool_key!r} since it was declared")
        return self.exported_frames[ring.output_pool_key]

    def _refused(self, reason: str, refused_resource: "str | None" = None) -> FrameProgramRefused:
        return FrameProgramRefused(self.name, reason, refused_resource)

    def _install(self, declaration: DeclarationStandIn) -> None:
        """Let go of every texture held under a name `declaration` names no more."""
        named = {held.name for held in declaration.held if held.kind != "export"}
        for name in [name for name in self.held if name not in named]:
            for texture in self.held.pop(name)[1]:
                texture.close()
        self.installed = declaration

    def _hold(self, held: _Held, extent: "tuple[int, int]", allocated: "list[str]") -> None:
        width, height = held.size_at(extent)
        shape = (held.kind, width, height, held.texture_format, tuple(held.usage))
        kept = self.held.get(held.name)
        if kept is not None and kept[0] == shape:
            return
        if kept is not None:
            for texture in self.held.pop(held.name)[1]:
                texture.close()
        textures: "list[Any]" = []
        try:
            for _ in range(2 if held.kind == "history" else 1):
                textures.append(
                    self.gpu.acquire_texture(width, height, held.texture_format, held.usage, stays_in_the_node=True)
                )
        except RuntimeError as refusal:
            for texture in textures:
                texture.close()
            if kept is not None:
                for name in allocated:
                    for texture in self.held.pop(name)[1]:
                        texture.close()
            raise self._refused(str(refusal), held.name) from refusal
        self.held[held.name] = (shape, textures)
        allocated.append(held.name)

    def _version_read(self, imported: int, named: str) -> "tuple[str, str | None]":
        """The frame the import `imported` reads where a frame names `named`, and the one it then
        awaits."""
        unfinished = self.gpu.frames_still_written
        read, awaited = self.leased.get(imported, (named, None))
        if read == named or named not in unfinished:
            return named, None
        if awaited is None:
            return read, named
        return (read, awaited) if awaited in unfinished else (awaited, named)

    def ran(self, frame: FrameStandIn) -> None:
        declaration = self.declaration
        assert declaration is not None
        if declaration is not self.installed:
            self._install(declaration)
        values = {**self.values, **frame.values}
        choices = {**self.choices, **frame.choices}
        flags = {**self.flags, **frame.flags}
        extent = frame.extent or self.extent
        assert extent is not None, "a program following the extent runs at one"
        if self.gpu.refusing == "past the budget":
            self.gpu.refusing = None
            raise FrameDroppedStandIn(f"frame program {self.name!r} has two frames on the GPU already")
        allocated: "list[str]" = []
        for held in declaration.held:
            if held.kind != "export":
                self._hold(held, extent, allocated)
        if self.gpu.refusing == "batch" or (
            self.gpu.refusing == "copy" and any(kind == "copy" for kind, *_ in declaration.entries)
        ):
            refused, self.gpu.refusing = self.gpu.refusing, None
            raise self._refused(f"the engine refused to run a pass: the GPU refused the {refused}")
        exported: "dict[str, Any]" = {}
        for held in declaration.held:
            if held.kind == "export":
                width, height = held.size_at(extent)
                try:
                    exported[held.name] = self.gpu.acquire_texture_from_node_output_pool(
                        held.name, held.ring.depth, width, height, held.texture_format, held.usage
                    )
                except RuntimeError as refusal:
                    raise FrameDroppedStandIn(f"frame program {self.name!r}: {refusal}") from refusal

        leased = {imported: self._version_read(imported, named) for imported, named in frame.imported.items()}

        def concrete(value: Any) -> Any:
            if isinstance(value, _Import):
                return leased[id(value)][0]
            if isinstance(value, _Held):
                if value.kind == "export":
                    return exported[value.name]
                return self.held[value.name][1][0]
            if isinstance(value, _View):
                textures = self.held[value.held.name][1]
                return textures[0] if value.view == "current" else textures[1]
            if isinstance(value, _Value):
                return values[id(value)]
            if isinstance(value, _Patched):
                written = bytearray(value.data)
                this_frame = values[id(value.value)]
                for offset in value.at:
                    written[offset : offset + len(this_frame)] = this_frame
                return bytes(written)
            if isinstance(value, _Selector):
                return concrete(value.candidates[choices.get(id(value), 0)])
            if isinstance(value, _ExtentRule):
                return tuple(max(side >> value.shift, 1) for side in extent)
            if isinstance(value, dict):
                return {name: concrete(each) for name, each in value.items()}
            if isinstance(value, list):
                return [concrete(each) for each in value]
            return value

        def reads_an_unnamed_import(value: Any) -> bool:
            if isinstance(value, _Import):
                return id(value) not in frame.imported
            if isinstance(value, _Selector):
                return reads_an_unnamed_import(value.candidates[choices.get(id(value), 0)])
            if isinstance(value, dict):
                return any(reads_an_unnamed_import(each) for each in value.values())
            if isinstance(value, list):
                return any(reads_an_unnamed_import(each) for each in value)
            return False

        for kind, _, arguments, name, enabled_by in declaration.entries:
            if (enabled_by is None or flags.get(enabled_by, True)) and reads_an_unnamed_import(arguments):
                raise self._refused(f"the {kind} {name!r} reads an import this frame names no frame for")

        for kind, _, arguments, name, _ in declaration.entries:
            # As the engine does, in the draws this frame leaves out too, and in the counts declared.
            counted = {**arguments, **(values.get(id(arguments.get("draw_counts"))) or {})}
            ranged = {each for each in ("first_range", "range_count") if counted.get(each) is not None}
            assert not ranged or arguments.get("index_ranges") is not None, (
                f"the {kind} {name!r} names {sorted(ranged)} and no index_ranges"
            )

        drawn: "list[Any]" = []
        names: "list[str]" = []
        for index, (kind, kernel, arguments, name, enabled_by) in enumerate(declaration.entries):
            if enabled_by is not None and not flags.get(enabled_by, True):
                continue
            names.append(name or f"{kind} {index} of this program")
            if kind == "copy":
                source = concrete(arguments["source"])
                self.gpu.copy_surface_to_surface(getattr(source, "surface_id", source), concrete(arguments["destination"]))
                continue
            if kind == "build_meshes_again":
                kernel.build_again(**arguments)
                drawn.append(kernel)
                continue
            assert sum(kernel is each for each in drawn) < self.times.DRAWS_OF_ONE_KERNEL, (
                "one kernel drawn more often than a batch holds"
            )
            resolved = concrete({name: each for name, each in arguments.items() if name != "draw_counts"})
            counts = arguments.get("draw_counts")
            if counts is not None and values.get(id(counts)) is not None:
                resolved.update(values[id(counts)])
            (kernel.dispatch if kind == "dispatch" else kernel.draw)(**resolved)
            drawn.append(kernel)
        self.values, self.choices, self.flags, self.extent = values, choices, flags, extent
        for shape_and_textures in self.held.values():
            if shape_and_textures[0][0] == "history":
                shape_and_textures[1].reverse()
        self.exported_frames = exported
        self.leased = leased
        frame.read_by_import = {imported: read for imported, (read, _) in leased.items()}
        self.gpu.batches.append(drawn)
        self.ticks += 1
        frame.tick = self.ticks
        frame.batch_number = len(self.gpu.batches)
        frame.gpu_times_of_completed_ticks = self.times_no_answer_carried
        self.times_no_answer_carried = [
            SimpleNamespace(
                tick=self.ticks,
                gpu_time_of_each_pass=[(name, self.times.DRAW_MS) for name in names],
                passes_without_a_time=self.times.PASSES_WITHOUT_A_TIME,
                gpu_execution_ms=self.times.GPU_EXECUTION_MS,
            )
        ]
        frame.cpu_ms_through_the_submit = self.times.THROUGH_THE_SUBMIT_MS
        frame.gpu_wait_ms = self.times.GPU_WAIT_MS
        frame.binding_resolution_ms = self.times.BINDING_RESOLUTION_MS
        frame.building_ms = self.times.BUILDING_MS
        frame.wire_ms = self.times.WIRE_MS
        frame.parent_decode_ms = self.times.PARENT_DECODE_MS
        frame.parent_other_ms = self.times.PARENT_OTHER_MS
        frame.sent_ns = self.times.SENT_NS
        frame.returned_ns = self.times.RETURNED_NS
        # Each declaration is all the node sends over its socket; a frame sends nothing there.
        frame.bytes_the_engine_read_from_this_helper = len(self.declarations)
        frame.bytes_of_the_requests_the_engine_read_from_this_helper = len(self.declarations)
        frame.host_waits_on_gpu_work_ms = 0.25
        frame.host_waits_on_gpu_work_in_the_submission_ms = 0.125
        frame.frames_in_flight = 2
