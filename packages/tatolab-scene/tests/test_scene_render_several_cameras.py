# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""One Scene Render draws its scene through several cameras: each into pictures of its own and of its
own size, over one scene held once, and one that cannot be drawn costs the others nothing."""

from __future__ import annotations

import struct
from dataclasses import replace
from pathlib import Path
from typing import Any
from weakref import WeakSet

import pytest

from scene_render_frame_program_stand_in import FrameDroppedStandIn
from scene_render_stand_ins import (
    EditorViewInputs,
    RecordingOutputPin,
    ValueInput,
    a_camera_at,
    a_scene_render,
    kernel_labeled,
    the_room,
)
from tatolab.scene import SceneRender, scene_render_labels
from tatolab.scene.scene_render_cameras_drawn import CameraDrawn, KernelsMadeOnce, PicturedCamera, log
from tatolab.scene.scene_render_materialx import MaterialXMaterials
from tatolab.scene.scene_render_uploaded_drawing import UploadedDrawing
from tatolab.scene.scene_state import SceneState
from test_scene_render_cameras import a_scene_of_two_cameras
from test_scene_render_depth_shown import asked_for
from test_scene_render_focus import A_LENS
from test_scene_render_instances import with_dots
from test_scene_render_labels import labeled
from test_scene_render_shadows import the_lit_room

FIRST, SECOND, THIRD = "scene render", "scene render of camera 2", "scene render of camera 3"
PICTURES = ("render", "scene_linear", "video_mask", "depth", "depth_shown", "motion")


def a_camera(path: str = "", width: int = 64, height: int = 32) -> Any:
    return PicturedCamera(*(RecordingOutputPin() for _ in range(8)), path, width, height)  # type: ignore[arg-type]


def eyes_drawn_from(ctx: Any) -> "list[tuple[float, ...]]":
    """Where each color pass was drawn from, in the order they ran."""
    draws = kernel_labeled(ctx, "scene-render-color").draws
    return [tuple(round(number, 3) for number in struct.unpack_from("<3f", draw["push_constants"], 64)) for draw in draws]


def size_of(written: Any) -> "tuple[int, int]":
    return written.width, written.height


def passes_named(program: Any) -> "list[str | None]":
    return [name for _, _, _, name, _ in program.declaration.entries]


def test_each_camera_is_drawn_from_its_own_eye_at_its_own_size_into_its_own_pictures(tmp_path: Path):
    flat = a_camera("/Flat", 48, 48)
    each_frame, ctx, states, render, _ = a_scene_render(camera=ValueInput("/Wide"), more_cameras=ValueInput([flat]))
    states.waiting.append(a_scene_of_two_cameras(tmp_path))
    each_frame(ctx)

    assert set(eyes_drawn_from(ctx)) == {(0.0, 0.0, 5.0), (3.0, 0.0, 9.0)}
    assert size_of(render.writes[-1]) == (64, 32)
    for name in PICTURES:
        pin: Any = getattr(flat, name)
        assert size_of(pin.writes[-1]) == (48, 48), name
        assert len(pin.writes) == 1 and pin.stamps == render.stamps, name
    assert len(flat.depth_in_focus.writes) == len(flat.lens_blur.writes) == 1  # type: ignore[attr-defined]


def test_the_scene_is_uploaded_and_its_shadows_drawn_once_however_many_cameras_see_it(tmp_path: Path):
    scene = SceneState(the_lit_room(tmp_path))

    def drawn_with(cameras: "list[Any]") -> "tuple[Any, list[Any]]":
        each_frame, ctx, states, _, _ = a_scene_render(more_cameras=ValueInput(cameras))
        states.waiting.append(scene)
        each_frame(ctx)
        each_frame(ctx)
        return ctx, [each for each in ctx.gpu_limited_access.buffers if each.usage != ["index"]]

    alone, alone_held = drawn_with([])
    several, several_held = drawn_with([a_camera(), a_camera()])

    shadows = [len(kernel_labeled(ctx, "scene-render-shadows").draws) for ctx in (alone, several)]
    assert shadows[0] > 0 and shadows[0] == shadows[1]
    assert [bytes(each.data) for each in several_held] == [bytes(each.data) for each in alone_held]
    # All a node holds but what is as large as a picture, which is a camera's own.
    held = [
        [(each.width, each.height, each.format) for each in ctx.gpu_limited_access.acquired
         if not each.held_by_a_frame_program and size_of(each) != (64, 32)]
        for ctx in (alone, several)
    ]
    assert held[0] == held[1]
    assert len(several.gpu_full_access.kernels) == len(alone.gpu_full_access.kernels), "through the kernels of the first"
    programs = several.gpu_limited_access.frame_programs
    assert list(programs) == [FIRST, SECOND, THIRD]
    first, second = passes_named(programs[FIRST]), passes_named(programs[SECOND])
    assert [name for name in first if name not in second] and not [name for name in second if name not in first]


@pytest.mark.parametrize("parts_on", [True, False])
def test_many_cameras_hold_no_more_textures_of_one_shape_than_a_node_may(tmp_path: Path, parts_on: bool):
    cameras = [a_camera("", 48 + number, 48) for number in range(7)]
    parts = {name: ValueInput(parts_on) for name in ("ambient_occlusion", "reflections", "bounced_light")}
    each_frame, ctx, states, render, _ = a_scene_render(more_cameras=ValueInput(cameras), **parts)
    states.waiting.append(SceneState(the_lit_room(tmp_path)))
    for _ in range(2):
        each_frame(ctx)
    assert [len(each.render.writes) for each in cameras] == [len(render.writes)] * 7 == [2] * 7


def test_cameras_of_one_size_draw_through_the_same_textures_and_keep_histories_of_their_own(tmp_path: Path):
    cameras = ValueInput([a_camera(), a_camera("", 48, 48), a_camera("", 48, 48)])
    each_frame, ctx, states, _, _ = a_scene_render(more_cameras=cameras, anti_aliasing=ValueInput(True))
    states.waiting.append(a_scene_of_two_cameras(tmp_path))
    each_frame(ctx)

    def named(kind: str) -> "list[set[str]]":
        return [
            {held.name for held in program.declaration.held if held.kind == kind}
            for program in ctx.gpu_limited_access.frame_programs.values()
        ]

    first, same_size, smaller, as_small = named("transient")
    assert first and same_size == first and smaller == as_small and not smaller & first
    histories = named("history")
    assert all(histories) and len(set.union(*histories)) == sum(map(len, histories)), "the engine holds them by name"


def test_a_camera_added_while_it_plays_is_drawn_and_one_taken_out_is_let_go_of(tmp_path: Path):
    cameras = ValueInput([])
    each_frame, ctx, states, render, _ = a_scene_render(more_cameras=cameras, anti_aliasing=ValueInput(True))
    states.waiting.append(a_scene_of_two_cameras(tmp_path))
    each_frame(ctx)
    declared = len(ctx.gpu_limited_access.frame_programs[FIRST].declarations)

    flat = a_camera("/Flat", 48, 48)
    cameras.value = [flat]
    each_frame(ctx)
    assert len(flat.render.writes) == 1 and ctx.gpu_limited_access.frame_programs[SECOND].held  # type: ignore[attr-defined]

    cameras.value = []
    each_frame(ctx)
    assert len(flat.render.writes) == 1 and not ctx.gpu_limited_access.frame_programs[SECOND].held  # type: ignore[attr-defined]
    pools = set(ctx.gpu_limited_access.pools)

    cameras.value = [flat]
    each_frame(ctx)
    assert len(flat.render.writes) == 2 and len(render.writes) == 4  # type: ignore[attr-defined]
    assert len(ctx.gpu_limited_access.frame_programs[FIRST].declarations) == declared, "the first is not declared again"
    assert set(ctx.gpu_limited_access.pools) == pools, "the engine holds each until the node ends"


def test_a_camera_taken_out_leaves_none_of_its_labels_held(tmp_path: Path, monkeypatch: Any):
    held: "WeakSet[Any]" = WeakSet()

    class Rows(scene_render_labels._RowsOfAPicture):
        def __init__(self) -> None:
            super().__init__()
            held.add(self)

    monkeypatch.setattr(scene_render_labels, "_RowsOfAPicture", Rows)
    cameras = ValueInput([a_camera()])
    each_frame, ctx, states, _, _ = a_scene_render(more_cameras=cameras)
    states.waiting.append(labeled(with_dots(str(the_room(tmp_path)), tmp_path, [[0, 0, 0]]), "car"))
    each_frame(ctx)
    assert len(held) == 2
    cameras.value = []
    each_frame(ctx)
    assert len(held) == 1


def test_a_camera_of_which_every_picture_is_held_is_dropped_alone_and_the_drop_is_counted(tmp_path: Path, monkeypatch: Any):
    flat, wide = a_camera("/Flat", 48, 48), a_camera("/Wide")
    each_frame, ctx, states, render, _ = a_scene_render(more_cameras=ValueInput([flat, wide]))
    states.waiting.append(a_scene_of_two_cameras(tmp_path))
    each_frame(ctx)
    program = ctx.gpu_limited_access.frame_programs[SECOND]
    ran = program.ran

    def every_picture_is_held(_: Any) -> None:
        raise FrameDroppedStandIn("every slot is held")

    monkeypatch.setattr(program, "ran", every_picture_is_held)
    with pytest.raises(FrameDroppedStandIn):
        each_frame(ctx)
    assert [len(each.writes) for each in (render, flat.render, wide.render)] == [2, 1, 2]  # type: ignore[attr-defined]

    monkeypatch.setattr(program, "ran", ran)
    each_frame(ctx)
    assert [len(each.writes) for each in (render, flat.render, wide.render)] == [3, 2, 3]  # type: ignore[attr-defined]


def test_a_camera_the_gpu_has_no_room_for_is_left_out_warned_about_once_and_the_others_drawn(tmp_path: Path, monkeypatch: Any):
    warned: "list[str]" = []
    monkeypatch.setattr(log, "warning", lambda message, **_: warned.append(message))
    flat = a_camera("/Flat", 48, 48)
    each_frame, ctx, states, render, _ = a_scene_render(more_cameras=ValueInput([flat]))
    acquire = ctx.gpu_limited_access.acquire_texture

    def no_room_at_48(width: int, height: int, *rest: Any, **named: Any) -> Any:
        if (width, height) == (48, 48):
            raise RuntimeError("the GPU has no memory left")
        return acquire(width, height, *rest, **named)

    monkeypatch.setattr(ctx.gpu_limited_access, "acquire_texture", no_room_at_48)
    states.waiting.append(a_scene_of_two_cameras(tmp_path))
    for _ in range(3):
        each_frame(ctx)

    assert len(render.writes) == 3 and not flat.render.writes and not ctx.not_ready  # type: ignore[attr-defined]
    left_out = [each for each in warned if "camera 2" in each]
    assert len(left_out) == 1 and "48x48" in left_out[0] and "no memory left" in left_out[0]


def test_what_the_engine_refuses_while_a_camera_is_laid_out_leaves_out_that_camera_alone(tmp_path: Path, monkeypatch: Any):
    warned: "list[str]" = []
    monkeypatch.setattr(log, "warning", lambda message, **_: warned.append(message))
    flat, wide = a_camera("/Flat", 48, 48), a_camera("/Wide")
    each_frame, ctx, states, render, _ = a_scene_render(more_cameras=ValueInput([flat, wide]))
    in_view = UploadedDrawing.in_view

    def refused_for_the_second(uploaded: UploadedDrawing, gpu: Any, name: str, *rest: Any) -> Any:
        if name.endswith(" of camera 2"):
            raise RuntimeError("the GPU has no memory left")
        return in_view(uploaded, gpu, name, *rest)

    monkeypatch.setattr(UploadedDrawing, "in_view", refused_for_the_second)
    states.waiting.append(a_scene_of_two_cameras(tmp_path))
    for _ in range(2):
        each_frame(ctx)
    assert [len(each.writes) for each in (render, flat.render, wide.render)] == [2, 0, 2]  # type: ignore[attr-defined]
    assert len(warned) == 1 and "camera 2" in warned[0] and "no memory left" in warned[0]


def test_a_new_scene_opens_where_only_another_camera_s_index_buffer_is_refused(tmp_path: Path, monkeypatch: Any):
    warned: "list[str]" = []
    monkeypatch.setattr(log, "warning", lambda message, **_: warned.append(message))
    beside = a_camera()
    each_frame, ctx, states, render, _ = a_scene_render(more_cameras=ValueInput([beside]))
    states.waiting.append(a_scene_of_two_cameras(tmp_path))
    each_frame(ctx)
    hold = UploadedDrawing._hold_the_index_buffer

    def refused_for_the_second(uploaded: UploadedDrawing, gpu: Any, name: str, *rest: Any) -> None:
        if name.endswith(" of camera 2"):
            raise RuntimeError("the GPU has no memory left")
        hold(uploaded, gpu, name, *rest)

    monkeypatch.setattr(UploadedDrawing, "_hold_the_index_buffer", refused_for_the_second)
    (tmp_path / "room").mkdir()
    states.waiting.append(SceneState(the_lit_room(tmp_path / "room")))
    each_frame(ctx)
    assert len(render.writes) == 2 and len(beside.render.writes) == 1 and not ctx.not_ready  # type: ignore[attr-defined]
    assert len(warned) == 1 and "hold its index buffer" in warned[0]


def test_a_camera_never_held_an_index_buffer_costs_the_node_s_own_and_the_editor_view_nothing(tmp_path: Path, monkeypatch: Any):
    warned: "list[str]" = []
    monkeypatch.setattr(log, "warning", lambda message, **_: warned.append(message))
    hold = UploadedDrawing._hold_the_index_buffer

    def refused_for_the_second(uploaded: UploadedDrawing, gpu: Any, name: str, *rest: Any) -> None:
        if name.endswith(" of camera 2"):
            raise RuntimeError("the GPU has no memory left")
        hold(uploaded, gpu, name, *rest)

    monkeypatch.setattr(UploadedDrawing, "_hold_the_index_buffer", refused_for_the_second)
    beside, editor = a_camera(), EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 1.0, 6.0), (0.0, 1.0, 0.0))
    each_frame, ctx, states, render, _ = a_scene_render(more_cameras=ValueInput([beside]), editor=editor)
    states.waiting.append(a_scene_of_two_cameras(tmp_path))
    each_frame(ctx)
    assert [len(pin.writes) for pin in (render, editor.editor_view, beside.render)] == [1, 1, 0]
    assert len(warned) == 1


def test_a_frame_the_node_s_own_camera_drops_is_drawn_for_none_and_the_next_for_all(tmp_path: Path):
    flat = a_camera("/Flat", 48, 48)
    each_frame, ctx, states, render, _ = a_scene_render(more_cameras=ValueInput([flat]))
    states.waiting.append(a_scene_of_two_cameras(tmp_path))
    each_frame(ctx)
    program = ctx.gpu_limited_access.frame_programs[FIRST]
    ran = program.ran

    def every_picture_is_held(_: Any) -> None:
        raise FrameDroppedStandIn("every slot is held")

    program.ran = every_picture_is_held
    with pytest.raises(FrameDroppedStandIn):
        each_frame(ctx)
    program.ran = ran
    each_frame(ctx)
    assert len(render.writes) == len(flat.render.writes) == 2  # type: ignore[attr-defined]


def test_a_camera_that_missed_a_frame_goes_on_from_none(tmp_path: Path):
    flat = a_camera("/Flat")
    each_frame, ctx, states, _, _ = a_scene_render(more_cameras=ValueInput([flat]))
    states.waiting.append(a_scene_of_two_cameras(tmp_path))

    def goes_on() -> "list[bool]":
        """Whether each camera's latest depth pass measures its motion from a frame before."""
        draws = kernel_labeled(ctx, "scene-render-depth").draws[-2:]
        return [struct.unpack_from("<4f", draw["bindings"]["frame_before"], 64)[3] > 0.5 for draw in draws]

    each_frame(ctx)
    assert goes_on() == [False, False]
    each_frame(ctx)
    assert goes_on() == [True, True]
    program, ran = ctx.gpu_limited_access.frame_programs[SECOND], ctx.gpu_limited_access.frame_programs[SECOND].ran

    def dropped(_: Any) -> None:
        raise FrameDroppedStandIn("every slot is held")

    program.ran = dropped
    with pytest.raises(FrameDroppedStandIn):
        each_frame(ctx)
    program.ran = ran
    each_frame(ctx)
    assert goes_on() == [True, False]


def test_rays_through_one_scene_light_every_camera(tmp_path: Path):
    beside = a_camera("", 48, 48)
    each_frame, ctx, states, _, _ = a_scene_render(more_cameras=ValueInput([beside]), traces_rays=True, bounced_light=ValueInput(True))
    states.waiting.append(SceneState(the_lit_room(tmp_path)))
    made = len(ctx.gpu_limited_access.compute_kernels)
    for _ in range(3):
        each_frame(ctx)
    assert len(ctx.gpu_limited_access.compute_kernels) == made, "no kernel is made during a frame"
    (built,) = ctx.gpu_limited_access.traced_scenes
    through = [
        [arguments["bindings"]["rays_scene"] for kind, _, arguments, _, _ in program.declaration.entries
         if kind == "dispatch" and "rays_scene" in arguments["bindings"]]
        for program in ctx.gpu_limited_access.frame_programs.values()
    ]
    assert through[0] and len(through[0]) == len(through[1]), "both cameras' rays are traced"
    assert all(structure is built for each in through for structure in each)
    assert len(beside.render.writes) == 3  # type: ignore[attr-defined]


def test_each_camera_finds_what_mirrors_show_while_its_own_lens_blurs_through_kernels_asked_for_once(
    tmp_path: Path, monkeypatch: Any
):
    told: "list[bool]" = []
    plan = MaterialXMaterials.plan

    def planned(self: Any, *given: Any) -> None:
        told.append(self.surfaces.tell_what_they_mirror)
        plan(self, *given)

    monkeypatch.setattr(MaterialXMaterials, "plan", planned)
    scene = tmp_path / "lens.usda"
    lens = A_LENS[A_LENS.index("def Camera") :]
    scene.write_text(A_LENS + lens.replace('"Lens"', '"Sharp"').replace("float fStop = 2", ""))
    blurred = [a_camera("/Lens"), a_camera("/Lens", 48, 48)]
    cameras = ValueInput(blurred)
    each_frame, ctx, states, _, _ = a_scene_render(
        camera=ValueInput("/Sharp"), more_cameras=cameras, reflections=ValueInput(True)
    )
    states.waiting.append(SceneState(str(scene)))
    each_frame(ctx)
    of_the_pass = asked_for(ctx)
    asked = [each for each in ctx.gpu_limited_access.requested if each.arguments["label"] in of_the_pass]
    assert len(asked) == len(of_the_pass) == 3, "one of each, for both"
    shown = {label: request.build() for label, request in of_the_pass.items()}["scene-render-depth-shown"]

    told.clear()
    for frames in (1, 2):
        each_frame(ctx)
        assert len(shown.draws) == 2 * frames, "the sharp camera draws none"
    assert ctx.lens_blur.writes[-1] == 0.0 and all(each.lens_blur.writes[-1] > 0 for each in blurred)
    assert size_of(blurred[1].depth_shown.writes[-1]) == (48, 48)
    assert told and all(told), "the surfaces every camera draws through go on telling it"

    cameras.value = []
    each_frame(ctx)
    told.clear()
    each_frame(ctx)
    assert told == [False] and len(shown.draws) == 4


def test_a_kernel_is_made_once_and_one_refused_stays_refused():
    asked: "list[dict[str, Any]]" = []

    class Gpu:
        def create_graphics_kernel(self, **arguments: Any) -> object:
            asked.append(arguments)
            if arguments["label"] == "refused":
                raise RuntimeError("no such kernel here")
            return object()

    kernels = KernelsMadeOnce(Gpu())
    assert kernels.create_graphics_kernel(label="lit") is kernels.create_graphics_kernel(label="lit")
    assert kernels.create_graphics_kernel(label="lit") is not kernels.create_graphics_kernel(label="lit", samplers={})
    for _ in range(2):
        with pytest.raises(RuntimeError, match="no such kernel here"):
            kernels.create_graphics_kernel(label="refused")
    assert [each["label"] for each in asked] == ["lit", "lit", "refused"]


def test_more_cameras_is_a_pin_group_of_each_cameras_pictures_and_size():
    more_cameras = {group.name: group for group in SceneRender.pin_groups}["more_cameras"]
    assert {member.port for member in more_cameras.members} == {
        *PICTURES, "depth_in_focus", "lens_blur", "camera", "width", "height",
    }
    assert replace(a_camera(), width=10).width == 10
