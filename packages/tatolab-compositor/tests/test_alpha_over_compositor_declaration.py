# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`AlphaOverCompositor`'s declaration, its kernels, its dispatches and their push-constant blocks, with no GPU.

The pixels are proven on a runtime by the integration suite's
`test_alpha_over_compositor.py`.
"""

import importlib.metadata
import struct
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import pytest

import tatolab.compositor.alpha_over_compositor as alpha_over_compositor_module
from tatolab.compositor import AlphaOverCompositor, AlphaOverLayer
from tatolab.compositor.alpha_over_compositor import (
    MOST_TEXTURES_ONE_DISPATCH_LAYERS,
    AlphaOverCompositing,
    FrameProgramRefused,
    AlphaOverKernels,
    alpha_over_compute_kernel_slang,
    layers_of_each_dispatch,
    pack_layer_placements,
)
from tatolab.sdk._node_declaration import (
    NODE_DECLARATION_EXECUTION_STAMP,
    NODE_DECLARATION_INPUT_PORTS_STAMP,
    NODE_DECLARATION_OUTPUT_PORTS_STAMP,
)
from tatolab.sdk._node_function import NodeFunction
from tatolab.sdk._node_type_source_reader import read_retired_declarations_from_module_source

PIN_GROUPS_STAMP = "__tatolab_node_pin_groups__"


def test_the_node_declares_its_canvas_size_a_group_of_layers_and_one_rgba8_texture_output():
    input_ports = getattr(AlphaOverCompositor, NODE_DECLARATION_INPUT_PORTS_STAMP)
    output_ports = getattr(AlphaOverCompositor, NODE_DECLARATION_OUTPUT_PORTS_STAMP)
    (layers,) = getattr(AlphaOverCompositor, PIN_GROUPS_STAMP)

    assert [(port["name"], port["pin_default"]) for port in input_ports] == [
        ("width", 1920),
        ("height", 1080),
    ]
    assert [port["name"] for port in output_ports] == ["video"]
    assert output_ports[0]["pin_declaration"]["pin_type"] == {
        "kind": "is",
        "pin_type": {"type": "texture", "pixel_formats": ["rgba8_unorm"]},
    }
    assert layers["name"] == "layers"
    assert [port["name"] for port in layers["inputs"]] == ["picture", "x", "y", "opacity"]
    picture = layers["inputs"][0]
    assert picture["pin_declaration"] == {
        "pin_type": {"kind": "is", "pin_type": {"type": "texture"}},
        "flow": "stream",
    }
    assert picture["delivery_profile"] == "newest"
    assert [port["pin_default"] for port in layers["inputs"][1:]] == [0, 0, 1.0]
    assert layers["inputs"][3]["pin_declaration"]["annotations"]["range"] == {
        "minimum": 0.0,
        "maximum": 1.0,
    }
    assert layers["outputs"] == []
    assert getattr(AlphaOverCompositor, NODE_DECLARATION_EXECUTION_STAMP)["mode"] == "reactive"


def test_the_module_declares_its_node_in_no_retired_form():
    module_path = Path(alpha_over_compositor_module.__file__)

    assert (
        read_retired_declarations_from_module_source(
            alpha_over_compositor_module.__name__, str(module_path), module_path.read_text()
        )
        == []
    )


@pytest.mark.parametrize(
    "layer_count, layers_of_each",
    [
        (0, []),
        (1, [range(0, 1)]),
        (8, [range(0, 8)]),
        (9, [range(0, 8), range(8, 9)]),
        (15, [range(0, 8), range(8, 15)]),
        (16, [range(0, 8), range(8, 15), range(15, 16)]),
    ],
)
def test_up_to_eight_layers_take_one_dispatch_and_each_one_after_lays_up_to_seven_more(
    layer_count, layers_of_each
):
    assert layers_of_each_dispatch(layer_count) == layers_of_each


def test_one_dispatchs_push_constant_block_packs_each_placement_at_its_std430_offset():
    block = pack_layer_placements([(0, 0, 1.0, True), (-3, 7, 0.25, True), (0, 0, 1.0, False)])

    assert len(block) == 48
    assert struct.unpack_from("<iifi", block, 0) == (0, 0, 1.0, 1)
    assert struct.unpack_from("<iifi", block, 16) == (-3, 7, 0.25, 1)
    assert struct.unpack_from("<iifi", block, 32) == (0, 0, 1.0, 0)


@pytest.mark.parametrize("texture_count", [1, 3, MOST_TEXTURES_ONE_DISPATCH_LAYERS])
def test_the_kernel_is_generated_for_the_textures_its_dispatch_lays(texture_count):
    kernel_slang = alpha_over_compute_kernel_slang(texture_count)

    for index in range(texture_count):
        assert f"Sampler2D layer_{index}_texture;" in kernel_slang
        assert f"placements.layers[{index}]" in kernel_slang
    assert f"Sampler2D layer_{texture_count}_texture;" not in kernel_slang
    assert f"LayerPlacement layers[{texture_count}];" in kernel_slang
    assert (
        f"[[vk::binding({texture_count}, 0)]] [format(\"rgba8\")] RWTexture2D<float4>"
        in kernel_slang
    )
    assert "above + below * (1.0 - above.a)" in kernel_slang


@pytest.mark.parametrize("texture_count", [0, MOST_TEXTURES_ONE_DISPATCH_LAYERS + 1])
def test_a_kernel_past_the_push_constant_block_is_refused(texture_count):
    with pytest.raises(ValueError, match="1 to 8 textures"):
        alpha_over_compute_kernel_slang(texture_count)


class _OneFramePin:
    """A layer's picture pin holding one frame, or none, until another is put on it."""

    def __init__(self, frame: Any) -> None:
        self._frame = frame

    def put(self, frame: Any) -> None:
        self._frame = frame

    def read(self) -> Any:
        frame, self._frame = self._frame, None
        return frame


class _RecordingKernel:
    def __init__(self, texture_count: int) -> None:
        self.texture_count = texture_count
        self.closed = False

    def close(self) -> None:
        self.closed = True


class _Selector:
    def __init__(self, candidates: "list[Any]") -> None:
        self.candidates = candidates


class _RecordingProgram:
    """A frame program as far as the compositor reaches it. Each import reads the picture named for
    it, but one of `still_written_by_the_gpu` leaves the one read before; a frame holds each value
    the frame before left, and runs its dispatches into `dispatches`."""

    def __init__(self, name: str, gpu: "_RecordingGpu") -> None:
        self.name = name
        self.gpu = gpu
        self.declarations: "list[_RecordingDeclaration]" = []
        self.held: "dict[Any, Any]" = {}
        self.read_last: "dict[str, str]" = {}
        self.exported_texture: Any = None

    def declare(self, extent: "tuple[int, int]") -> "_RecordingDeclaration":
        return _RecordingDeclaration(self)

    def frame(self) -> "_RecordingFrame":
        return _RecordingFrame(self)

    def exported(self, ring: Any) -> Any:
        assert ring is self.declarations[-1].ring
        return self.exported_texture


class _RecordingDeclaration:
    def __init__(self, program: _RecordingProgram) -> None:
        self._program = program
        self.ring: Any = None
        self.imports: "list[str]" = []
        self.dispatches: "list[dict[str, Any]]" = []

    def __enter__(self) -> "_RecordingDeclaration":
        return self

    def __exit__(self, exception_type: Any, *_: Any) -> bool:
        if exception_type is None:
            assert len(self.imports) <= 16, "a program names sixteen imports at most"
            kernels = [dispatch["kernel"] for dispatch in self.dispatches]
            assert all(kernels.count(kernel) <= 2 for kernel in kernels), "a kernel runs twice at most"
            self._program.declarations.append(self)
            self._program.held.clear()
            self._program.read_last.clear()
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

    def selector(self, name: str, candidates: "list[Any]") -> _Selector:
        return _Selector(candidates)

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


class _RecordingFrame:
    def __init__(self, program: _RecordingProgram) -> None:
        self._program = program
        self._declaration = program.declarations[-1]
        self._named: "dict[str, str]" = {}
        self._extent = (0, 0)

    def __enter__(self) -> "_RecordingFrame":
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

    def choose(self, selector: _Selector, candidate: int) -> None:
        self._program.held[selector] = selector.candidates[candidate]

    def import_frame(self, imported: str, frame: Any) -> None:
        assert imported in self._declaration.imports
        surface_id = frame if isinstance(frame, str) else frame.surface_id
        if surface_id in self._program.gpu.unpooled:
            raise ValueError(f"{surface_id} is not a pooled frame")
        self._named[imported] = surface_id

    def surface_id_read_by(self, imported: str) -> "str | None":
        return self._program.read_last[imported]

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
            imported: program.read_last.get(imported, surface_id)
            if surface_id in gpu.still_written_by_the_gpu
            else surface_id
            for imported, surface_id in self._named.items()
        }
        program.read_last = dict(read)
        program.exported_texture = gpu.a_new_texture(*self._extent)
        for dispatch in self._declaration.dispatches:
            bindings = {}
            for binding, bound in dispatch["bindings"].items():
                chosen = program.held[bound] if isinstance(bound, _Selector) else bound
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


class _RecordingGpu:
    """The GPU as far as the compositor reaches it: each texture a new name, each kernel and dispatch recorded."""

    def __init__(self) -> None:
        self.kernels: "list[dict[str, Any]]" = []
        self.kernels_made: "list[_RecordingKernel]" = []
        self.dispatches: "list[dict[str, Any]]" = []
        self.programs: "dict[str, _RecordingProgram]" = {}
        #: Each frame of a program, with the surface named for each import.
        self.pictures_named: "list[tuple[str, dict[str, str]]]" = []
        self.still_written_by_the_gpu: "set[str]" = set()
        self.refused: "set[str]" = set()
        self.unpooled: "set[str]" = set()
        #: What the next frame of the program of each name raises.
        self.raises_next: "dict[str, BaseException]" = {}
        self._textures_handed_out = 0

    def create_compute_kernel(self, source, push_constant_size, bindings) -> _RecordingKernel:
        texture_count = len(bindings) - 1
        self.kernels.append({"texture_count": texture_count, "push_constant_size": push_constant_size})
        kernel = _RecordingKernel(texture_count)
        self.kernels_made.append(kernel)
        return kernel

    def frame_program(self, name: str) -> _RecordingProgram:
        return self.programs.setdefault(name, _RecordingProgram(name, self))

    def a_new_texture(self, width: int, height: int) -> SimpleNamespace:
        self._textures_handed_out += 1
        return SimpleNamespace(
            surface_id=f"texture-{self._textures_handed_out}",
            width=width,
            height=height,
            format="rgba8_unorm",
        )


def _a_picture(surface_id: str, timestamp_ns: int = 1000) -> SimpleNamespace:
    return SimpleNamespace(
        surface_id=surface_id, width=8, height=8, color="srgb", timestamp_ns=timestamp_ns
    )


def _layers(layer_count: int, *, frames_on: "set[int]") -> "list[AlphaOverLayer]":
    return [
        AlphaOverLayer(
            picture=_OneFramePin(  # type: ignore[arg-type]
                _a_picture(f"frame-{index}") if index in frames_on else None
            ),
            x=index,
            y=-index,
            opacity=0.5,
        )
        for index in range(layer_count)
    ]


def _composite_one_frame(
    gpu: _RecordingGpu,
    kernels: AlphaOverKernels,
    layers: "list[AlphaOverLayer]",
    compositing: "AlphaOverCompositing | None" = None,
) -> "list[tuple[Any, Any]]":
    written: "list[tuple[Any, Any]]" = []
    (compositing or AlphaOverCompositing()).composite_one_frame(
        gpu,  # type: ignore[arg-type]
        kernels,
        layers,
        (32, 16),
        lambda frame, timestamp_ns: written.append((frame, timestamp_ns)),
    )
    return written


def _placements_of(dispatch: "dict[str, Any]") -> "list[tuple[int, int, float, int]]":
    return [
        struct.unpack_from("<iifi", dispatch["push_constants"], 16 * index)
        for index in range(dispatch["texture_count"])
    ]


def test_nine_layers_build_one_kernel_for_eight_textures_and_one_for_two():
    gpu = _RecordingGpu()

    AlphaOverKernels(gpu, 9)  # type: ignore[arg-type]

    assert gpu.kernels == [
        {"texture_count": 8, "push_constant_size": 128},
        {"texture_count": 2, "push_constant_size": 32},
    ]


def test_kernels_replaced_by_those_of_another_count_close_each_kernel():
    gpu = _RecordingGpu()
    kernels = AlphaOverKernels(gpu, 9)  # type: ignore[arg-type]

    kernels.close()

    assert [kernel.closed for kernel in gpu.kernels_made] == [True, True]


def test_a_ninth_layer_is_laid_over_the_composite_of_the_first_eight_and_published_on_layer_0s_frame():
    gpu = _RecordingGpu()
    kernels = AlphaOverKernels(gpu, 9)  # type: ignore[arg-type]

    written = _composite_one_frame(gpu, kernels, _layers(9, frames_on={0, 8}))

    first, second = gpu.dispatches
    assert first["texture_count"] == 8
    assert _placements_of(first) == [(0, 0, 0.5, 1)] + [
        (index, -index, 0.5, 0) for index in range(1, 8)
    ]
    assert second["texture_count"] == 2
    assert second["bindings"]["layer_0_texture"] == first["bindings"]["composite_output"]
    assert _placements_of(second) == [(0, 0, 1.0, 1), (8, -8, 0.5, 1)]
    ((frame, timestamp_ns),) = written
    assert timestamp_ns == 1000
    assert frame.surface_id == second["bindings"]["composite_output"]
    assert (frame.width, frame.height) == (32, 16)


def test_a_layer_added_while_playing_waits_for_the_kernels_of_its_count():
    """Mental-revert: dispatch every layer held, and the third layer's texture is bound to the
    two-layer kernel, which declares no binding for it."""
    gpu = _RecordingGpu()
    kernels_of_two = AlphaOverKernels(gpu, 2)  # type: ignore[arg-type]

    _composite_one_frame(gpu, kernels_of_two, _layers(3, frames_on={0, 1, 2}))

    (dispatch,) = gpu.dispatches
    assert dispatch["texture_count"] == 2
    assert _placements_of(dispatch) == [(0, 0, 0.5, 1), (1, -1, 0.5, 1)]


def test_a_layer_taken_out_while_playing_is_left_out_of_the_kernels_of_the_count_before():
    gpu = _RecordingGpu()
    kernels_of_three = AlphaOverKernels(gpu, 3)  # type: ignore[arg-type]

    _composite_one_frame(gpu, kernels_of_three, _layers(2, frames_on={0, 1}))

    (dispatch,) = gpu.dispatches
    assert dispatch["texture_count"] == 3
    assert _placements_of(dispatch) == [(0, 0, 0.5, 1), (1, -1, 0.5, 1), (0, 0, 0.0, 0)]


def test_a_compositor_with_no_layer_wired_writes_nothing():
    gpu = _RecordingGpu()
    kernels = AlphaOverKernels(gpu, 0)  # type: ignore[arg-type]

    written = _composite_one_frame(gpu, kernels, [])

    assert (gpu.kernels, gpu.dispatches, written) == ([], [], [])


def test_a_first_layer_wired_while_playing_waits_for_the_kernels_of_its_count():
    """Mental-revert: composite with the kernels built for no layer, and no dispatch writes a
    composite to publish."""
    gpu = _RecordingGpu()
    kernels_of_none = AlphaOverKernels(gpu, 0)  # type: ignore[arg-type]

    written = _composite_one_frame(gpu, kernels_of_none, _layers(1, frames_on={0}))

    assert (gpu.dispatches, written) == ([], [])


def test_each_picture_is_sampled_as_its_producer_wrote_it_and_one_that_never_came_binds_the_backmost():
    """Mental-revert: bind each layer's own import whether or not it has a picture, and the second
    layer's names none, so the dispatch finds nothing to read."""
    gpu = _RecordingGpu()

    _composite_one_frame(gpu, AlphaOverKernels(gpu, 3), _layers(3, frames_on={0, 2}))  # type: ignore[arg-type]

    (dispatch,) = gpu.dispatches
    assert [dispatch["bindings"][f"layer_{index}_texture"] for index in range(3)] == [
        "frame-0",
        "frame-0",
        "frame-2",
    ]
    assert [present for *_, present in _placements_of(dispatch)] == [1, 0, 1]
    assert dispatch["group_count"] == (4, 2, 1)


@pytest.mark.parametrize("layer_count, program_count", [(15, 1), (16, 2), (29, 2), (30, 3)])
def test_past_fifteen_layers_each_further_program_lays_over_the_composite_before_it(
    layer_count, program_count
):
    """Mental-revert: declare every dispatch in one program, and it names more imports than one
    holds."""
    gpu = _RecordingGpu()
    kernels = AlphaOverKernels(gpu, layer_count)  # type: ignore[arg-type]

    written = _composite_one_frame(gpu, kernels, _layers(layer_count, frames_on=set(range(layer_count))))

    assert len(gpu.programs) == program_count
    laid: "list[str]" = []
    for before, dispatch in zip([None, *gpu.dispatches], gpu.dispatches):
        textures = [
            dispatch["bindings"][f"layer_{index}_texture"] for index in range(dispatch["texture_count"])
        ]
        if before is not None:
            assert textures.pop(0) == before["bindings"]["composite_output"]
        laid += textures
    assert laid == [f"frame-{index}" for index in range(layer_count)]
    ((frame, _),) = written
    assert frame.surface_id == gpu.dispatches[-1]["bindings"]["composite_output"]


def test_a_layer_on_a_slower_rate_has_its_picture_named_on_every_composite_with_nothing_declared_again():
    """Mental-revert: name a layer's picture only as it arrives, and the second composite reads
    nothing for it, so the engine lets its claim go and claims it again for the third."""
    gpu = _RecordingGpu()
    kernels = AlphaOverKernels(gpu, 2)  # type: ignore[arg-type]
    layers = _layers(2, frames_on={0, 1})
    compositing = AlphaOverCompositing()

    for composite in range(3):
        layers[0].picture.put(_a_picture(f"video-{composite}"))  # type: ignore[attr-defined]
        _composite_one_frame(gpu, kernels, layers, compositing)

    assert [named["layer-1-picture"] for _, named in gpu.pictures_named] == ["frame-1"] * 3
    assert len(gpu.programs["alpha-over-0"].declarations) == 1


def test_a_slower_layers_picture_still_written_leaves_the_one_before_and_holds_no_composite_back():
    gpu = _RecordingGpu()
    kernels = AlphaOverKernels(gpu, 2)  # type: ignore[arg-type]
    layers = _layers(2, frames_on={0, 1})
    compositing = AlphaOverCompositing()
    _composite_one_frame(gpu, kernels, layers, compositing)

    layers[0].picture.put(_a_picture("video-1", 2000))  # type: ignore[attr-defined]
    layers[1].picture.put(_a_picture("mask-1"))  # type: ignore[attr-defined]
    gpu.still_written_by_the_gpu = {"mask-1"}
    ((_, while_written),) = _composite_one_frame(gpu, kernels, layers, compositing)
    gpu.still_written_by_the_gpu = set()
    layers[0].picture.put(_a_picture("video-2", 3000))  # type: ignore[attr-defined]
    ((_, once_finished),) = _composite_one_frame(gpu, kernels, layers, compositing)

    assert [dispatch["bindings"]["layer_1_texture"] for dispatch in gpu.dispatches] == [
        "frame-1",
        "frame-1",
        "mask-1",
    ]
    assert (while_written, once_finished) == (2000, 3000)


def test_a_backmost_picture_still_written_is_published_once_and_under_its_own_time():
    """Mental-revert: publish the composite of each run, and the first picture goes out twice, the
    second time under the time of a picture it does not show."""
    gpu = _RecordingGpu()
    kernels = AlphaOverKernels(gpu, 1)  # type: ignore[arg-type]
    layers = _layers(1, frames_on={0})
    compositing = AlphaOverCompositing()

    ((_, first),) = _composite_one_frame(gpu, kernels, layers, compositing)
    layers[0].picture.put(_a_picture("video-1", 2000))  # type: ignore[attr-defined]
    gpu.still_written_by_the_gpu = {"video-1"}
    while_written = _composite_one_frame(gpu, kernels, layers, compositing)
    gpu.still_written_by_the_gpu = set()
    ((_, once_finished),) = _composite_one_frame(gpu, kernels, layers, compositing)

    assert (first, while_written, once_finished) == (1000, [], 2000)


@pytest.mark.parametrize("why", ["refused", "unpooled"])
def test_a_layers_refused_picture_fails_one_composite_and_the_one_before_it_is_laid_again(why):
    """Mental-revert: go on holding the picture refused, and no composite runs until its layer
    sends another; let every layer's go, and the other layer's only picture is lost."""
    gpu = _RecordingGpu()
    kernels = AlphaOverKernels(gpu, 3)  # type: ignore[arg-type]
    layers = _layers(3, frames_on={0, 1})
    compositing = AlphaOverCompositing()
    _composite_one_frame(gpu, kernels, layers, compositing)

    layers[0].picture.put(_a_picture("video-1", 2000))  # type: ignore[attr-defined]
    layers[1].picture.put(_a_picture("bad"))  # type: ignore[attr-defined]
    layers[2].picture.put(_a_picture("logo"))  # type: ignore[attr-defined]
    setattr(gpu, why, {"bad"})
    with pytest.raises((FrameProgramRefused, ValueError), match="layer-1-picture"):
        _composite_one_frame(gpu, kernels, layers, compositing)
    ((_, timestamp_ns),) = _composite_one_frame(gpu, kernels, layers, compositing)

    assert timestamp_ns == 2000
    assert [gpu.dispatches[-1]["bindings"][f"layer_{index}_texture"] for index in range(3)] == [
        "video-1",
        "frame-1",
        "logo",
    ]


def test_a_program_the_engine_refuses_is_declared_again():
    """Mental-revert: keep what was declared, and a program a released kernel invalidated is
    refused on every frame after."""
    gpu = _RecordingGpu()
    kernels = AlphaOverKernels(gpu, 1)  # type: ignore[arg-type]
    layers = _layers(1, frames_on={0})
    compositing = AlphaOverCompositing()
    gpu.raises_next["alpha-over-0"] = FrameProgramRefused("alpha-over-0", "its kernel was released")

    with pytest.raises(FrameProgramRefused):
        _composite_one_frame(gpu, kernels, layers, compositing)
    assert _composite_one_frame(gpu, kernels, layers, compositing) == [], "its picture is let go"
    layers[0].picture.put(_a_picture("video-1", 2000))  # type: ignore[attr-defined]

    ((_, timestamp_ns),) = _composite_one_frame(gpu, kernels, layers, compositing)
    assert timestamp_ns == 2000
    assert len(gpu.programs["alpha-over-0"].declarations) == 2


class _FrameDropped(BaseException):
    """As the runtime's `FrameDroppedAtTheFramesInFlightBudget`, which is no `Exception`."""


def test_a_composite_dropped_in_its_second_program_is_laid_whole_in_the_next_run():
    """Mental-revert: take the backmost picture as read once the first program ran, and the
    composite is never published."""
    gpu = _RecordingGpu()
    kernels = AlphaOverKernels(gpu, 16)  # type: ignore[arg-type]
    layers = _layers(16, frames_on={0, 15})
    compositing = AlphaOverCompositing()
    gpu.raises_next["alpha-over-1"] = _FrameDropped()

    with pytest.raises(_FrameDropped):
        _composite_one_frame(gpu, kernels, layers, compositing)
    ((_, timestamp_ns),) = _composite_one_frame(gpu, kernels, layers, compositing)

    assert timestamp_ns == 1000
    assert [name for name, _ in gpu.pictures_named] == ["alpha-over-0", "alpha-over-1"] * 2


def test_a_new_canvas_size_place_or_opacity_declares_nothing():
    gpu = _RecordingGpu()
    kernels = AlphaOverKernels(gpu, 1)  # type: ignore[arg-type]
    compositing = AlphaOverCompositing()

    for canvas, opacity in (((32, 16), 0.5), ((64, 8), 0.25)):
        layer = AlphaOverLayer(picture=_OneFramePin(_a_picture("video")), opacity=opacity)  # type: ignore[arg-type]
        compositing.composite_one_frame(gpu, kernels, [layer], canvas, lambda *_: None)  # type: ignore[arg-type]

    assert [dispatch["group_count"] for dispatch in gpu.dispatches] == [(4, 2, 1), (8, 1, 1)]
    assert [_placements_of(dispatch)[0][2] for dispatch in gpu.dispatches] == [0.5, 0.25]
    assert len(gpu.programs["alpha-over-0"].declarations) == 1


def test_the_node_is_written_as_one_function():
    assert isinstance(AlphaOverCompositor, NodeFunction)
    (layers,) = AlphaOverCompositor.pin_groups
    assert (layers.attribute, layers.slot_class) == ("layers", AlphaOverLayer)


def test_the_installed_entry_point_names_the_node_by_its_own_import_path():
    """A node is identified by `module:qualname`, so a catalog entry naming it any
    other way cannot be described."""
    (entry_point,) = [
        entry_point
        for entry_point in importlib.metadata.entry_points(group="tatolab.nodes")
        if entry_point.name == "AlphaOverCompositor"
    ]

    assert entry_point.value == (
        f"{AlphaOverCompositor.__module__}:{AlphaOverCompositor.__qualname__}"
    )
