# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render declares its stage camera's frame once as a frame program and runs each later
frame from what that frame changes: a value such as the exposure, the shadows drawn only after a
change, the reflections once there is a frame before, and a new size, which the program's extent
follows. A part turned on or off, or a scene taken up, declares the program again, as does a new
size while the picture is not anti-aliased and its reflections read the light the node keeps."""

from __future__ import annotations

import struct
from pathlib import Path
from typing import Any

import pytest

from scene_render_frame_program_stand_in import ARENA_OVERFLOW
from scene_render_stand_ins import GpuStandIn, RecordingKernel, ValueInput, a_scene_render, kernel_labeled, the_room
from materialx_stand_ins import (
    StandInGpu,
    StandInTextures,
    a_scene_render_s_materials,
    copies_what_is_behind, draws_far_sides,
    drawn_by,
    ready_passes,
    values_of_the_draw,
    view_from,
)
from test_materialx_shaders import the_parquet
from test_preview_surfaces_through_materialx import the_surfaces
from tatolab.sdk import NodeOutputTextureRing
from tatolab.scene import SceneState, scene_render_frame_program
from tatolab.scene.scene_render_frame_passes import TONE_MAP_PUSH_CONSTANT_FORMAT, FramePass
from tatolab.scene.scene_render_frame_program import (
    ARENA_BYTES_FOR_VALUES,
    DECLARATION_RETRIED_AFTER_FRAMES,
    FRAME_PROGRAM_DELTA_ARENA_BYTES,
    WARNING_INTERVAL_SECONDS,
    Choice,
    Counts,
    FramePlan,
    ListsWalked,
    PerFrame,
    PerFrameAt,
    ProgramTextureRefused,
    SceneFrameProgram,
    structure_of,
)

#: The name Scene Render keeps its frame program under.
PROGRAM = "scene render"


def declarations(ctx: object) -> int:
    """How many times Scene Render declared its frame program."""
    return len(ctx.gpu_limited_access.frame_programs[PROGRAM].declarations)  # type: ignore[attr-defined]


def test_the_frame_is_declared_once_and_later_frames_run_from_their_values(tmp_path: Path):
    each_frame, ctx, states, render, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    for _ in range(5):
        each_frame(ctx)

    assert declarations(ctx) == 1, "the frames after the first change nothing the program declares"
    assert ctx.gpu_limited_access.frame_programs[PROGRAM].ticks == 5
    assert len(render.writes) == 5
    assert len(kernel_labeled(ctx, "scene-render-reflections").draws) == 4, (
        "the reflections, declared with the first frame, run once there is a frame before"
    )


def test_a_value_a_frame_changes_reaches_its_pass_without_declaring_again(tmp_path: Path):
    exposure = ValueInput(1.0)
    each_frame, ctx, states, _, _ = a_scene_render(exposure=exposure)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    exposure.value = 2.5
    each_frame(ctx)
    tone_map = kernel_labeled(ctx, "scene-render-tone-map")
    scene_linear = kernel_labeled(ctx, "scene-render-scene-linear")

    assert declarations(ctx) == 1
    for kernel in (tone_map, scene_linear):
        assert struct.unpack(TONE_MAP_PUSH_CONSTANT_FORMAT, kernel.draws[-1]["push_constants"])[0] == 2.5


def test_a_new_size_follows_the_program_s_extent_without_declaring_again(tmp_path: Path):
    width = ValueInput(64)
    # Anti-aliased, as Scene Render draws unless told otherwise: the reflections read the
    # anti-aliasing's history, which the program holds, rather than a light the node keeps.
    each_frame, ctx, states, render, _ = a_scene_render(
        width=width, anti_aliasing=ValueInput(True), light_wrap=ValueInput(0.5)
    )
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    width.value = 96
    each_frame(ctx)

    assert declarations(ctx) == 1
    assert kernel_labeled(ctx, "scene-render-light-wrap-0").draws[-1]["extent"] == (48, 16)
    color = ctx.gpu_full_access.kernels[0].draws[-1]
    assert color["extent"] == (96, 32)
    assert [(target.width, target.height) for target in color["color_targets"]] == [(96, 32)] * 3
    assert (render.writes[-1].width, render.writes[-1].height) == (96, 32)


def test_turning_a_part_on_or_off_declares_again_and_lets_go_of_its_pictures(tmp_path: Path):
    anti_aliasing = ValueInput(False)
    each_frame, ctx, states, _, _ = a_scene_render(anti_aliasing=anti_aliasing)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    each_frame(ctx)
    anti_aliasing.value = True
    each_frame(ctx)
    each_frame(ctx)
    anti_aliasing.value = False
    each_frame(ctx)

    assert declarations(ctx) == 3, "once, then once for each change of a part"
    histories = [draw["color_targets"][0] for draw in kernel_labeled(ctx, "scene-render-anti-aliasing").draws]
    assert len(histories) == 2 and all(texture.closed for texture in histories)


def test_values_past_the_arena_are_declared_as_they_are_and_the_rest_taken_per_frame():
    small, large = PerFrame(bytes(64)), PerFrame(bytes(ARENA_BYTES_FOR_VALUES))
    plan = FramePlan([FramePass("materialx", object(), {"bindings": {"pixelCB": large}, "push_constants": small})])

    structure, marked = structure_of(plan)

    assert marked.values == [small], "the largest value is left out of the arena"
    ((*_, arguments),) = structure
    assert dict(arguments)["push_constants"] == ("per frame", 0, 64)
    assert dict(dict(arguments)["bindings"])["pixelCB"] == large.data, "declared as it is"


def test_a_value_within_a_tuple_past_the_arena_is_declared_as_it_is():
    # The budget counts a value a tuple holds, so the value it leaves out is the one declared as
    # it is: taken out of the arena, not left in it uncounted.
    small, large = PerFrame(bytes(64)), PerFrame(bytes(ARENA_BYTES_FOR_VALUES))
    plan = FramePlan([FramePass("materialx", object(), {"bindings": {"pixelCB": (large,)}, "push_constants": small})])

    structure, marked = structure_of(plan)

    assert marked.values == [small], "the largest value is left out of the arena"
    ((*_, arguments),) = structure
    assert dict(dict(arguments)["bindings"])["pixelCB"] == (large.data,), "declared as it is"


def test_a_value_shared_by_many_passes_takes_the_arena_once_and_stays_taken_per_frame():
    # The engine lays a value out once however many passes take it: twenty passes taking one
    # kilobyte need one kilobyte of the arena.
    shared, small = PerFrame(bytes(1024)), PerFrame(bytes(64))
    passes = [FramePass(f"draw {index}", object(), {"push_constants": shared}) for index in range(20)]
    plan = FramePlan([*passes, FramePass("tone map", object(), {"push_constants": small})])

    _, marked = structure_of(plan)

    assert marked.values == [shared, small], "nothing is declared as it is"
    assert plan.passes[0].arguments["push_constants"] is shared


def test_materials_sharing_their_push_constants_past_the_arena_counted_for_each_pass_declare_nothing_as_it_is():
    # As the 50-material stage's frame lays out: 33 MaterialX draws sharing the 124 bytes of
    # push constants that follow the camera, each with a uniform buffer and counts of its own.
    # Counted once for each draw the push constants take 33 x 128 bytes and the frame is past the
    # budget; counted once, everything fits and is taken per frame.
    constants = PerFrame(bytes(124))
    draws = [
        FramePass(
            "materialx",
            object(),
            {"push_constants": constants, "bindings": {"pixelCB": PerFrame(bytes(400))}, "draw_counts": Counts({"index_count": 6})},
        )
        for _ in range(33)
    ]
    plan = FramePlan(draws)
    counted_for_each_draw = 33 * (128 + 400 + 32)
    assert counted_for_each_draw > ARENA_BYTES_FOR_VALUES

    _, marked = structure_of(plan)

    assert len(marked.values) == 34, "the shared push constants and every draw's uniform buffer"
    assert all(isinstance(value, PerFrame) for value in plan.passes[0].arguments["bindings"].values())


def test_draw_counts_take_the_arena_too():
    # Each draw's counts take 28 bytes of the arena, laid out at 16-byte boundaries: with them,
    # the values here are past the budget and the largest is declared as it is.
    large = PerFrame(bytes(ARENA_BYTES_FOR_VALUES - 64))
    draws = [FramePass("draw", object(), {"push_constants": large, "draw_counts": Counts({"vertex_count": 3})})]
    draws += [FramePass("draw", object(), {"draw_counts": Counts({"vertex_count": 3})}) for _ in range(4)]
    plan = FramePlan(draws)

    _, marked = structure_of(plan)

    assert marked.values == [], "the large value is declared as it is to leave room for the counts"
    assert plan.passes[0].arguments["push_constants"] == large.data


def test_a_part_refused_again_once_left_out_raises_rather_than_laying_the_frame_out_again(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    import tatolab.scene.scene_render_occlusion as occlusion_module

    monkeypatch.setattr(occlusion_module.log, "warning", lambda message, **attrs: None)
    tries: "list[int]" = []

    def refusing_the_occlusion_whatever_it_runs(self: Any, gpu: Any, plan: Any) -> Any:
        tries.append(1)
        assert len(tries) < 10, "the frame is laid out again and again"
        raise ProgramTextureRefused("ambient occlusion", "occlusion", "the GPU refused it")

    monkeypatch.setattr(SceneFrameProgram, "run", refusing_the_occlusion_whatever_it_runs)
    each_frame, ctx, states, render, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))

    with pytest.raises(RuntimeError, match="already draws without"):
        each_frame(ctx)
    assert len(tries) == 2, "laid out once with the occlusion, once without"
    assert render.writes == []


def test_the_stand_in_program_answers_no_frame_exported_by_a_declaration_no_frame_of_has_run():
    # As the engine does: what the frame before a declaration exported is not the new
    # declaration's, so a node reading it back before a frame runs is told so.
    gpu = GpuStandIn()
    program = gpu.frame_program("exporting")
    ring = NodeOutputTextureRing("rgba8_unorm", ["texture_binding"])
    with program.declare(extent=(8, 4)) as declaration:
        declaration.export_of_the_extent(ring)
    with program.frame():
        pass
    assert program.exported(ring) is not None

    with program.declare(extent=(8, 4)) as declaration:
        declaration.export_of_the_extent(ring)

    with pytest.raises(RuntimeError, match="exported nothing"):
        program.exported(ring)


def test_a_refused_declaration_reports_the_node_not_ready_and_warns_once_for_its_structure(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    import tatolab.scene.scene_render as scene_render_module

    warnings: "list[str]" = []
    monkeypatch.setattr(scene_render_module.log, "warning", lambda message, **attrs: warnings.append(message))
    anti_aliasing = ValueInput(False)
    each_frame, ctx, states, render, _ = a_scene_render(anti_aliasing=anti_aliasing)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    gpu = ctx.gpu_limited_access
    gpu.refusing = "declaration"
    for _ in range(3):
        each_frame(ctx)
    program = gpu.frame_programs[PROGRAM]

    assert program.declarations_sent == 1, "a structure refused is not declared again"
    assert render.writes == [] and program.ticks == 0
    assert len(ctx.not_ready) == 3 and all(ARENA_OVERFLOW in reason for reason in ctx.not_ready)
    assert len(warnings) == 1 and ARENA_OVERFLOW in warnings[0], warnings

    anti_aliasing.value = True
    each_frame(ctx)
    assert program.declarations_sent == 2, "another structure is declared"
    assert len(warnings) == 2, "and warned about once"

    gpu.refusing = None
    ready_reports = ctx.ready_reports
    anti_aliasing.value = False
    each_frame(ctx)
    assert program.declarations_sent == 3 and len(render.writes) == 1
    assert ctx.ready_reports == ready_reports + 1, "drawn again, the node is ready"


def test_a_refused_structure_is_declared_again_after_its_frames_and_draws_once_accepted(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    import tatolab.scene.scene_render as scene_render_module

    warnings: "list[str]" = []
    monkeypatch.setattr(scene_render_module.log, "warning", lambda message, **attrs: warnings.append(message))
    each_frame, ctx, states, render, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    gpu = ctx.gpu_limited_access
    gpu.refusing = "declaration"
    for _ in range(1 + DECLARATION_RETRIED_AFTER_FRAMES):
        each_frame(ctx)
    program = gpu.frame_programs[PROGRAM]

    assert program.declarations_sent == 2, "declared, then once again after its frames"
    assert len(warnings) == 1, "warned about once for its structure"

    gpu.refusing = None
    for _ in range(DECLARATION_RETRIED_AFTER_FRAMES - 1):
        each_frame(ctx)
    assert program.declarations_sent == 2 and render.writes == []
    ready_reports = ctx.ready_reports
    each_frame(ctx)
    assert program.declarations_sent == 3 and len(render.writes) == 1, "a refusal that passed is drawn"
    assert ctx.ready_reports == ready_reports + 1


def test_a_declaration_raising_for_a_bug_in_the_node_raises(tmp_path: Path):
    each_frame, ctx, states, render, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    ctx.gpu_limited_access.refusing = "declaration with a bug"

    with pytest.raises(ValueError, match="a bug in what the node declares"):
        each_frame(ctx)
    assert ctx.not_ready == [] and render.writes == []


def a_frame_whose_uniform_buffer_is_past_the_arena(eye: int) -> FramePlan:
    """One MaterialX draw whose uniform buffer, past the arena, follows an eye at `eye`."""
    kernel = RecordingKernel({"fragment_source": "[[vk::binding(0, 0)]] cbuffer pixelCB"})
    values = struct.pack("<i", eye) + bytes(ARENA_BYTES_FOR_VALUES)
    return FramePlan([FramePass("materialx", kernel, {"bindings": {"pixelCB": PerFrame(values)}, "push_constants": PerFrame(bytes(64))})])


def warnings_of(monkeypatch: pytest.MonkeyPatch) -> "list[tuple[str, dict[str, Any]]]":
    import tatolab.scene.scene_render_frame_program as frame_program_module

    warned: "list[tuple[str, dict[str, Any]]]" = []
    monkeypatch.setattr(frame_program_module.log, "warning", lambda message, **attrs: warned.append((message, attrs)))
    return warned


def test_a_value_declared_as_it_is_that_changes_each_frame_warns_once_then_once_an_interval(
    monkeypatch: pytest.MonkeyPatch,
):
    import tatolab.scene.scene_render_frame_program as frame_program_module

    warned = warnings_of(monkeypatch)
    now = [100.0]
    monkeypatch.setattr(frame_program_module, "_seconds_now", lambda: now[0])
    program, gpu = SceneFrameProgram("spilled"), GpuStandIn()
    for eye in range(10):
        program.run(gpu, a_frame_whose_uniform_buffer_is_past_the_arena(eye))
        now[0] += 0.1

    assert len(gpu.frame_programs["spilled"].declarations) == 10, "each frame declares the program again"
    assert len(warned) == 1, warned
    message, attrs = warned[0]
    needed = ARENA_BYTES_FOR_VALUES + 16 + 64
    assert message == (
        f"Scene Render declares its frame program again: the uniform buffer `pixelCB` of pass 0 "
        f"(`materialx`), {ARENA_BYTES_FOR_VALUES + 4} bytes, changes, and is declared as it is "
        f"since the frame's per-frame values need {needed} bytes, past the {ARENA_BYTES_FOR_VALUES} "
        f"of the {FRAME_PROGRAM_DELTA_ARENA_BYTES}-byte arena they may take"
    ), message
    assert attrs["declarations_since_the_last_warning"] == 1

    now[0] += WARNING_INTERVAL_SECONDS
    program.run(gpu, a_frame_whose_uniform_buffer_is_past_the_arena(11))

    assert len(warned) == 2, "warned again once the interval passed"
    assert warned[1][0].startswith("Scene Render declares its frame program again each frame: "), warned[1][0]
    assert warned[1][1]["declarations_since_the_last_warning"] == 9, "the eight held back and this one"


def test_a_single_declaration_again_after_the_interval_is_not_said_to_be_each_frame(
    monkeypatch: pytest.MonkeyPatch,
):
    import tatolab.scene.scene_render_frame_program as frame_program_module

    warned = warnings_of(monkeypatch)
    now = [100.0]
    monkeypatch.setattr(frame_program_module, "_seconds_now", lambda: now[0])
    program, gpu = SceneFrameProgram("now and then"), GpuStandIn()
    program.run(gpu, a_frame_whose_uniform_buffer_is_past_the_arena(0))
    program.run(gpu, a_frame_whose_uniform_buffer_is_past_the_arena(1))
    now[0] += WARNING_INTERVAL_SECONDS
    program.run(gpu, a_frame_whose_uniform_buffer_is_past_the_arena(2))

    assert len(warned) == 2, warned
    assert warned[1][1]["declarations_since_the_last_warning"] == 1
    assert warned[1][0].startswith("Scene Render declares its frame program again: "), (
        f"one declaration again since the last warning is not each frame: {warned[1][0]}"
    )


def test_values_declared_as_they_are_that_hold_never_warn_however_alike_their_passes_are_named(
    monkeypatch: pytest.MonkeyPatch,
):
    # Two MaterialX draws of one name each hold a value past the arena of its own that never
    # changes; the program is declared again for a pass added, which no value declared as it is
    # caused.
    warned = warnings_of(monkeypatch)
    kernel = RecordingKernel({"fragment_source": "[[vk::binding(0, 0)]] cbuffer pixelCB"})
    first, second = bytes([1]) * (ARENA_BYTES_FOR_VALUES + 16), bytes([2]) * (ARENA_BYTES_FOR_VALUES + 16)

    def a_frame(added: bool) -> FramePlan:
        draws = [FramePass("materialx", kernel, {"bindings": {"pixelCB": PerFrame(values)}}) for values in (first, second)]
        return FramePlan(draws + ([FramePass("tone map", kernel, {"bindings": {"pixelCB": bytes(16)}})] if added else []))

    program, gpu = SceneFrameProgram("alike"), GpuStandIn()
    program.run(gpu, a_frame(False))
    _, marked = structure_of(a_frame(True))
    assert len(marked.as_they_are) == 2, "both values are declared as they are"
    program.run(gpu, a_frame(True))

    assert len(gpu.frame_programs["alike"].declarations) == 2, "declared again for the pass added"
    assert warned == []


def test_values_that_fit_the_arena_changing_each_frame_never_warn(monkeypatch: pytest.MonkeyPatch):
    warned = warnings_of(monkeypatch)
    program, gpu = SceneFrameProgram("fitting"), GpuStandIn()
    kernel = RecordingKernel({"fragment_source": "[[vk::binding(0, 0)]] cbuffer pixelCB"})
    for eye in range(10):
        values = PerFrame(struct.pack("<i", eye) + bytes(252))
        program.run(gpu, FramePlan([FramePass("materialx", kernel, {"bindings": {"pixelCB": values}})]))

    assert len(gpu.frame_programs["fitting"].declarations) == 1
    assert warned == []


def test_each_frame_reports_the_program_it_ran_and_what_the_engine_answered_of_it(tmp_path: Path):
    anti_aliasing = ValueInput(False)
    each_frame, ctx, states, _, _ = a_scene_render(anti_aliasing=anti_aliasing)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    each_frame(ctx)
    anti_aliasing.value = True
    each_frame(ctx)

    for name, as_the_frames_answered in (
        ("frame program declarations", [1, 1, 2]),
        ("frame program ticks", [1, 2, 3]),
        ("bytes of requests to the engine", [1, 1, 2]),
        ("blocked on the GPU since the last frame ms", [0.25] * 3),
        ("submission, blocked on the GPU ms", [0.125] * 3),
        ("frames on the GPU", [2] * 3),
        ("face points", [0] * 3),
    ):
        assert ctx.values[name] == as_the_frames_answered, name
    value_bytes = ctx.values["frame program value bytes"]
    assert len(value_bytes) == 3
    assert all(0 < count <= ARENA_BYTES_FOR_VALUES for count in value_bytes), (
        f"each frame names the bytes of the per-frame values its program lays out: {value_bytes}"
    )


#: Where a MaterialX draw's uniform buffer holds the eye in each of its two materials' values, as
#: a hand-built layout of known offsets lays them out.
EYE_OFFSETS = (16, 288)


def a_materialx_draw_seen_from(eye: "tuple[float, float, float]", kernel: Any = None) -> FramePass:
    """A MaterialX draw whose 544-byte uniform buffer holds `eye` at `EYE_OFFSETS` and values of
    its materials that never change everywhere else, the eye written in per frame."""
    seen_from = struct.pack("<3f", *eye)
    values = bytearray(bytes(range(256)) * 2 + bytes(32))
    for offset in EYE_OFFSETS:
        values[offset : offset + len(seen_from)] = seen_from
    eye_value = PerFrame(seen_from)
    return FramePass(
        "materialx",
        kernel or object(),
        {"bindings": {"pixelCB": PerFrameAt(bytes(values), eye_value, EYE_OFFSETS)}},
    )


def test_a_uniform_buffer_s_declared_bytes_hold_when_only_the_eye_written_into_them_moves():
    kernel = object()
    near = FramePlan([a_materialx_draw_seen_from((0.0, 1.6, 4.4), kernel)])
    far = FramePlan([a_materialx_draw_seen_from((3.3, 1.9, 2.8), kernel)])

    near_structure, near_marked = structure_of(near)
    far_structure, far_marked = structure_of(far)

    assert near_structure == far_structure, "the bytes declared once are the same from either eye"
    assert [value.data for value in far_marked.values] == [struct.pack("<3f", 3.3, 1.9, 2.8)], "the eye alone"


def test_an_eye_written_into_a_declared_uniform_buffer_moves_each_frame_without_declaring_again():
    kernel = RecordingKernel({"fragment_source": "[[vk::binding(0, 0)]] cbuffer pixelCB"})
    program, gpu = SceneFrameProgram("seen from a moving eye"), GpuStandIn()
    eyes = [(0.0, 1.6, 4.4), (1.0, 1.7, 4.2), (3.3, 1.9, 2.8)]
    for eye in eyes:
        program.run(gpu, FramePlan([a_materialx_draw_seen_from(eye, kernel)]))

    assert len(gpu.frame_programs["seen from a moving eye"].declarations) == 1
    drawn = kernel.draws[-1]["bindings"]["pixelCB"]
    assert drawn == a_materialx_draw_seen_from(eyes[-1]).arguments["bindings"]["pixelCB"].data, (
        "the last frame draws its own eye at every offset over the bytes declared once"
    )


def test_bytes_an_eye_is_written_into_take_the_arena_s_budget_for_the_eye_alone():
    # Twenty-one draws of 9 KiB uniform buffers, about 190 KiB, sharing one eye of 12 bytes.
    eye = PerFrame(struct.pack("<3f", 0.0, 1.6, 4.4))
    draws = [
        FramePass("materialx", object(), {"bindings": {"pixelCB": PerFrameAt(bytes(9 * 1024), eye, EYE_OFFSETS)}})
        for _ in range(21)
    ]
    plan = FramePlan(draws)

    _, marked = structure_of(plan)

    assert marked.values == [eye], "nothing is declared as it is"
    assert all(isinstance(each.arguments["bindings"]["pixelCB"], PerFrameAt) for each in plan.passes)


def test_bytes_whose_written_value_is_declared_as_it_is_are_declared_whole_with_the_value_in_them():
    large = PerFrame(bytes([7]) * (ARENA_BYTES_FOR_VALUES + 16))
    plan = FramePlan(
        [FramePass("materialx", object(), {"bindings": {"pixelCB": PerFrameAt(bytes(ARENA_BYTES_FOR_VALUES + 64), large, (32,))}})]
    )

    _, marked = structure_of(plan)

    assert marked.values == []
    declared = plan.passes[0].arguments["bindings"]["pixelCB"]
    assert declared == bytes(32) + large.data + bytes(16), "the bytes with the value written in, as they are"


def the_eye_is_marked_in_the_values_of(textures: Any) -> None:
    """Each draw of the surfaces of `textures` marks where its uniform buffer holds the eye, which
    alone changes with it."""
    gpu = StandInGpu()
    materials = a_scene_render_s_materials(gpu)
    ready_passes(materials, gpu, textures)
    near, far = (0.25, 0.5, 4.75), (-3.5, 1.75, 2.125)

    def drawn_from(eye: "tuple[float, float, float]") -> "list[tuple[PerFrameAt, bytes]]":
        return [
            (each.arguments["bindings"]["pixelCB"], values_of_the_draw(each))
            for each in drawn_by(materials, gpu, textures, view_from(eye))
            if not copies_what_is_behind(each) and not draws_far_sides(each)
        ]

    for (_, first), (marked, second) in zip(drawn_from(near), drawn_from(far), strict=True):
        assert isinstance(marked, PerFrameAt) and marked.at, "the uniform buffer says where the eye lies"
        assert marked.value.data == struct.pack("<3f", *far)
        for offset in marked.at:
            assert second[offset : offset + 12] == marked.value.data, offset
        changed = [at for at, (one, other) in enumerate(zip(first, second)) if one != other]
        assert changed, "the eyes differ"
        assert all(any(offset <= at < offset + 12 for offset in marked.at) for at in changed)


def test_a_preview_surface_s_uniform_buffer_says_where_its_layout_holds_the_eye(tmp_path: Path):
    the_eye_is_marked_in_the_values_of(the_surfaces(tmp_path).drawing_textures())


def test_a_materialx_document_s_uniform_buffer_says_where_its_layout_holds_the_eye(tmp_path: Path):
    the_eye_is_marked_in_the_values_of(StandInTextures(the_parquet(tmp_path)))


class CountedReads(dict):
    """A pass's arguments, counting how often they are walked."""

    walked = 0

    def items(self) -> Any:
        self.walked += 1
        return super().items()


def test_a_program_is_declared_with_what_each_pass_draws_and_again_where_that_changes():
    program, gpu, kernel = SceneFrameProgram("what it draws"), GpuStandIn(), RecordingKernel({"fragment_source": ""})
    for draws in (("Chrome", "Brass"), ("Chrome", "Brass"), ("Chrome", "Paint"), ()):
        program.run(gpu, FramePlan([FramePass("material: Chrome and 1 more", kernel, {"bindings": {}}, draws=draws)]))
    declared = [declaration.entries[0][2].get("draws") for declaration in gpu.frame_programs["what it draws"].declarations]
    assert declared == [("Chrome", "Brass"), ("Chrome", "Paint"), None]


def test_a_pass_handed_on_from_frame_to_frame_is_walked_once_and_its_values_still_set():
    kernel = RecordingKernel({"fragment_source": "[[vk::binding(0, 0)]] cbuffer pixelCB"})
    program, gpu = SceneFrameProgram("the same pass"), GpuStandIn()
    constants, counts = PerFrame(bytes(4)), Counts({"instance_count": 1})
    held = FramePass("materialx", kernel, CountedReads(bindings={}, push_constants=constants, draw_counts=counts))
    program.run(gpu, FramePlan([held]))
    walked = held.arguments.walked

    for frame in range(1, 5):
        constants.data, counts.counts = struct.pack("<I", frame), {"instance_count": frame}
        program.run(gpu, FramePlan([held]))

    assert held.arguments.walked == walked, "only when it was declared"
    assert len(gpu.frame_programs["the same pass"].declarations) == 1
    assert kernel.draws[-1]["push_constants"] == struct.pack("<I", 4)
    assert kernel.draws[-1]["instance_count"] == 4


@pytest.mark.parametrize(
    ("changed", "walked_again"),
    [
        ({}, False),
        ({"push_constants": PerFrame(b"longer than before")}, True),
        ({"color_targets": ["another"]}, True),
        ({"index_count": 6}, True),
        ({"vertex_count": 3}, True),
        ({"bindings": {"lights": PerFrameAt(bytes(8), PerFrame(b"four"), (4,)), "atlas": "atlas", "images": []}}, True),
        ({"depth_target": Choice(("one", "two"), 1)}, False),
        ({"depth_target": Choice(("one", "three"), 1)}, True),
        ({"draw_counts": Counts({"instance_count": 9})}, False),
        ({"draw_counts": Counts({"index_count": 9})}, True),
    ],
)
def test_a_pass_made_anew_is_walked_only_where_it_differs_by_more_than_its_markers(
    changed: "dict[str, Any]", walked_again: bool, monkeypatch: pytest.MonkeyPatch
):
    kernel, images, lists = object(), [object() for _ in range(40)], ListsWalked()

    def a_plan(frame: int, **changed: Any) -> FramePlan:
        shared = PerFrame(struct.pack("<I", frame))
        arguments = {
            "bindings": {"lights": PerFrameAt(bytes(8), shared, (4,)), "atlas": "atlas", "images": images},
            "push_constants": PerFrame(struct.pack("<I", frame)),
            "color_targets": [kernel],
            "index_count": 3,
            "depth_target": Choice(("one", "two")),
            "draw_counts": Counts({"instance_count": frame}),
        }
        return FramePlan([FramePass("first", kernel, {"push_constants": shared}), FramePass("second", kernel, {**arguments, **changed})])

    structure_of(a_plan(0), lists)
    plan, walks = a_plan(1, **changed), []
    alone, marked_alone = structure_of(plan)
    walked = scene_render_frame_program._walked
    monkeypatch.setattr(scene_render_frame_program, "_walked", lambda value, *rest: walks.append(value) or walked(value, *rest))
    structure, marked = structure_of(plan, lists)

    assert bool(walks) == walked_again
    assert structure == alone
    assert (marked.values, marked.choices, marked.counts) == (marked_alone.values, marked_alone.choices, marked_alone.counts)
    assert marked.bytes_needed == marked_alone.bytes_needed


def test_a_pass_handed_on_behind_another_value_s_place_is_declared_with_its_own():
    kernel = RecordingKernel({"fragment_source": "[[vk::binding(0, 0)]] cbuffer pixelCB"})
    program, gpu = SceneFrameProgram("moved along"), GpuStandIn()
    held = FramePass("materialx", kernel, {"bindings": {}, "push_constants": PerFrame(b"held")})
    ahead = FramePass("depth", kernel, {"bindings": {}, "push_constants": PerFrame(b"next")})

    program.run(gpu, FramePlan([held]))
    program.run(gpu, FramePlan([ahead, held]))

    assert len(gpu.frame_programs["moved along"].declarations) == 2
    assert [draw["push_constants"] for draw in kernel.draws[-2:]] == [b"next", b"held"]


@pytest.mark.parametrize("raised_in", ["the declaration", "the frame"])
def test_an_error_that_only_looks_like_a_refusal_is_raised_as_it_is(
    raised_in: str, monkeypatch: pytest.MonkeyPatch
):
    lookalike = RuntimeError("a bug")
    lookalike.reason, lookalike.refused_resource = "a bug", "anti-aliasing light"  # type: ignore[attr-defined]

    def raises(*_: object) -> None:
        raise lookalike

    scene_program = SceneFrameProgram(PROGRAM)
    monkeypatch.setattr(
        scene_program, "_declare" if raised_in == "the declaration" else "_set_the_values", raises
    )
    with pytest.raises(RuntimeError) as raised:
        scene_program.run(GpuStandIn(), FramePlan(passes=[], extent=(8, 4)))

    assert raised.value is lookalike


def test_a_scene_s_textures_are_walked_once_however_many_draws_and_frames_take_them():
    # A scene binds its hundreds of textures in every draw: walked for each, they took most of the
    # processor time of a frame.
    textures = [object() for _ in range(448)]
    kernel, lists = object(), ListsWalked()

    def a_plan(bound: "list[object]") -> FramePlan:
        return FramePlan([FramePass(f"draw {n}", kernel, {"bindings": {"textures": bound}}) for n in range(3)])

    def walked(plan: FramePlan) -> "list[object]":
        structure, _ = structure_of(plan, lists)
        return [dict(dict(arguments)["bindings"])["textures"] for *_, arguments in structure]

    first = walked(a_plan(textures))
    later = [*walked(a_plan(textures)), *walked(a_plan(list(textures)))]
    assert all(each is first[0] for each in [*first, *later])

    textures[447] = object()
    changed = walked(a_plan(textures))
    assert changed[0] != first[0], "a list written into is another structure"
    assert changed[0] == walked(a_plan(textures))[0]


def test_a_long_list_holding_a_value_a_frame_changes_has_it_taken_per_frame():
    value = PerFrame(bytes(64))
    held = [*(object() for _ in range(40)), value]
    lists = ListsWalked()
    plan = FramePlan([FramePass("materialx", object(), {"bindings": {"held": held}})])

    for _ in range(2):
        _, marked = structure_of(plan, lists)
        assert marked.values == [value]
