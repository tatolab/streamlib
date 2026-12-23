# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The GPU as far as a compositing node reaches it, recording what each frame program ran."""

from types import SimpleNamespace
from typing import Any

from tatolab.sdk import FrameProgramRefused


class OneFramePin:
    """A picture pin holding one frame, or none, until another is put on it."""

    def __init__(self, frame: Any, link: str = "") -> None:
        self._frame = frame
        self.links = [link] if link else []

    def inbound_link_names(self) -> "list[str]":
        return self.links

    def put(self, frame: Any) -> None:
        self._frame = frame

    def read(self) -> Any:
        frame, self._frame = self._frame, None
        return frame


class RecordingKernel:
    def __init__(self, texture_count: int) -> None:
        self.texture_count = texture_count
        self.closed = False

    def close(self) -> None:
        self.closed = True


class Selector:
    def __init__(self, candidates: "list[Any]") -> None:
        self.candidates = candidates


class RecordingProgram:
    """A frame program as far as a compositing node reaches it. Each import reads the picture named for
    it, but for one of `still_written_by_the_gpu` it reads the one named before that, once finished, or
    the one read before; a frame holds each value
    the frame before left, and runs its dispatches into `dispatches`."""

    def __init__(self, name: str, gpu: "RecordingGpu") -> None:
        self.name = name
        self.gpu = gpu
        self.declarations: "list[RecordingDeclaration]" = []
        self.held: "dict[Any, Any]" = {}
        self.read_last: "dict[str, str]" = {}
        #: The picture each import named last and the GPU had yet to finish.
        self.awaited: "dict[str, str]" = {}
        self.exported_texture: Any = None

    def declare(self, extent: "tuple[int, int]") -> "RecordingDeclaration":
        return RecordingDeclaration(self)

    def frame(self) -> "RecordingFrame":
        return RecordingFrame(self)

    def exported(self, ring: Any) -> Any:
        assert ring is self.declarations[-1].ring
        return self.exported_texture


class RecordingDeclaration:
    def __init__(self, program: RecordingProgram) -> None:
        self._program = program
        self.ring: Any = None
        self.imports: "list[str]" = []
        self.dispatches: "list[dict[str, Any]]" = []

    def __enter__(self) -> "RecordingDeclaration":
        return self

    def __exit__(self, exception_type: Any, *_: Any) -> bool:
        if exception_type is None:
            assert len(self.imports) <= 16, "a program names sixteen imports at most"
            kernels = [dispatch["kernel"] for dispatch in self.dispatches]
            assert all(kernels.count(kernel) <= 2 for kernel in kernels), "a kernel runs twice at most"
            self._program.declarations.append(self)
            self._program.held.clear()
            self._program.read_last.clear()
            self._program.awaited.clear()
        return False

    def imported(self, name: str, kind: str, texture_format: str, usage: "list[str]") -> str:
        assert (kind, texture_format, usage) == ("texture", "rgba8_unorm", ["texture_binding"])
        assert name not in self.imports
        self.imports.append(name)
        return name

    def transient_of_the_extent(self, name: str, texture_format: str, usage: "list[str]") -> str:
        assert (texture_format, usage) == ("rgba8_unorm", ["storage_binding", "texture_binding"])
        return name

    def export_of_the_extent(self, ring: Any) -> str:
        assert self.ring is None
        self.ring = ring
        return "the export"

    def per_frame_bytes(self, name: str, initial: bytes) -> Any:
        return name, len(initial)

    def per_frame_group_count(self, name: str) -> str:
        return name

    def selector(self, name: str, candidates: "list[Any]") -> Selector:
        return Selector(candidates)

    def dispatch(self, kernel, bindings, group_count, push_constants, name) -> None:
        assert len(bindings) == kernel.texture_count + 1
        self.dispatches.append(
            {
                "kernel": kernel,
                "bindings": bindings,
                "group_count": group_count,
                "push_constants": push_constants,
            }
        )


class RecordingFrame:
    def __init__(self, program: RecordingProgram) -> None:
        self._program = program
        self._declaration = program.declarations[-1]
        self._named: "dict[str, str]" = {}
        self._extent = (0, 0)

    def __enter__(self) -> "RecordingFrame":
        return self

    def __exit__(self, exception_type: Any, *_: Any) -> bool:
        if exception_type is None:
            self._run()
        return False

    def set_extent(self, width: int, height: int) -> None:
        self._extent = (width, height)

    def set_group_count(self, value: Any, group_count: "tuple[int, int, int]") -> None:
        self._program.held[value] = group_count

    def set(self, value: "tuple[str, int]", data: bytes) -> None:
        assert len(data) == value[1]
        self._program.held[value] = data

    def choose(self, selector: Selector, candidate: int) -> None:
        self._program.held[selector] = selector.candidates[candidate]

    def import_frame(self, imported: str, frame: Any) -> None:
        assert imported in self._declaration.imports
        surface_id = frame if isinstance(frame, str) else frame.surface_id
        if surface_id in self._program.gpu.unpooled:
            raise ValueError(f"{surface_id} is not a pooled frame")
        self._named[imported] = surface_id

    def surface_id_read_by(self, imported: str) -> "str | None":
        return self._program.read_last[imported]

    def _picture_finished_for(self, imported: str, surface_id: str) -> str:
        still_written = self._program.gpu.still_written_by_the_gpu
        if surface_id not in still_written:
            return surface_id
        awaited = self._program.awaited.get(imported)
        if awaited is not None and awaited not in still_written:
            return awaited
        return self._program.read_last.get(imported, surface_id)

    def _run(self) -> None:
        program, gpu = self._program, self._program.gpu
        gpu.pictures_named.append((program.name, dict(self._named)))
        raised = gpu.raises_next.pop(program.name, None)
        if raised is not None:
            raise raised
        for imported, surface_id in self._named.items():
            if surface_id in gpu.refused:
                raise FrameProgramRefused(program.name, f"the frame imported for {imported} is refused")
        # An import holds for one frame, so one a dispatch reads and this frame does not name is missing.
        read = {
            imported: self._picture_finished_for(imported, surface_id)
            for imported, surface_id in self._named.items()
        }
        program.awaited = {
            imported: surface_id
            for imported, surface_id in self._named.items()
            if surface_id in gpu.still_written_by_the_gpu
        }
        program.read_last = dict(read)
        program.exported_texture = gpu.a_new_texture(*self._extent)
        for dispatch in self._declaration.dispatches:
            bindings = {}
            for binding, bound in dispatch["bindings"].items():
                chosen = program.held[bound] if isinstance(bound, Selector) else bound
                if chosen in self._declaration.imports:
                    chosen = read[chosen]
                elif chosen == "the export":
                    chosen = program.exported_texture.surface_id
                bindings[binding] = chosen
            gpu.dispatches.append(
                {
                    "texture_count": dispatch["kernel"].texture_count,
                    "bindings": bindings,
                    "group_count": program.held[dispatch["group_count"]],
                    "push_constants": program.held[dispatch["push_constants"]],
                }
            )


class RecordingGpu:
    """The GPU as far as a compositing node reaches it: each texture a new name, each kernel and dispatch recorded."""

    def __init__(self) -> None:
        self.kernels: "list[dict[str, Any]]" = []
        self.kernels_made: "list[RecordingKernel]" = []
        self.dispatches: "list[dict[str, Any]]" = []
        self.programs: "dict[str, RecordingProgram]" = {}
        #: Each frame of a program, with the surface named for each import.
        self.pictures_named: "list[tuple[str, dict[str, str]]]" = []
        self.still_written_by_the_gpu: "set[str]" = set()
        self.refused: "set[str]" = set()
        self.unpooled: "set[str]" = set()
        #: What the next frame of the program of each name raises.
        self.raises_next: "dict[str, BaseException]" = {}
        self._textures_handed_out = 0

    def create_compute_kernel(self, source, push_constant_size, bindings) -> RecordingKernel:
        texture_count = len(bindings) - 1
        self.kernels.append({"texture_count": texture_count, "push_constant_size": push_constant_size})
        kernel = RecordingKernel(texture_count)
        self.kernels_made.append(kernel)
        return kernel

    def frame_program(self, name: str) -> RecordingProgram:
        return self.programs.setdefault(name, RecordingProgram(name, self))

    def a_new_texture(self, width: int, height: int) -> SimpleNamespace:
        self._textures_handed_out += 1
        return SimpleNamespace(
            surface_id=f"texture-{self._textures_handed_out}",
            width=width,
            height=height,
            format="rgba8_unorm",
        )


def a_picture(surface_id: str, timestamp_ns: int = 1000) -> SimpleNamespace:
    return SimpleNamespace(
        surface_id=surface_id, width=8, height=8, color="srgb", timestamp_ns=timestamp_ns
    )
