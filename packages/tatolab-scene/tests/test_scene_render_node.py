# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene Render node opens the stage a Scene node sends, uploads its drawing, draws it into its
color and depth pictures every frame, follows a moved prim on the open stage without opening it
again, and is not ready, saying why, without a stage it can open."""

from __future__ import annotations

import re
import struct
import tomllib
from pathlib import Path
from typing import Any

import numpy
import pytest
import tatolab.scene.scene_render
import tatolab.scene.scene_render_opened_stage
from scene_render_frame_program_stand_in import FrameDroppedStandIn
from scene_render_stand_ins import (
    driving,
    A_ROOM_WITH_A_FLOOR_USDA,
    THE_FLOOR_RAISED,
    THE_FLOOR_RAISED_AND_PAINTED,
    EditorViewInputs,
    ValueInput,
    a_camera_at,
    a_scene_render,
    geometry,
    image_copy_draws,
    kernel_labeled,
    matte_kernel,
    the_room,
    uploaded,
)
from tatolab.scene import SceneRender, SceneState, _native
from tatolab.scene.scene_render_timings import SCENE_RENDER_TIMED_PARTS
from tatolab.scene.scene_render_card_slots import CARD_IMAGE_SLOTS, card_binding_names
from tatolab.scene.scene_render_shaders import (
    SCENE_RENDER_PUSH_CONSTANT_FORMAT,
    SCENE_RENDER_VERTEX_SLANG,
)
from tatolab.sdk import Vector3


def test_the_scene_render_declares_a_scene_input_and_a_render_and_a_depth_picture():
    declared: "dict[str, Any]" = {member.port: member.pin_declaration for member in SceneRender.members}

    assert {"scene", "width", "height", "exposure", "render", "depth"} <= set(declared)


def test_a_scene_render_without_a_stage_is_not_ready_and_draws_nothing():
    each_frame, ctx, _, render, _ = a_scene_render()
    each_frame(ctx)

    assert ctx.not_ready and "link a Scene node's `stage`" in ctx.not_ready[-1]
    assert render.writes == []
    assert all(not kernel.draws for kernel in ctx.gpu_full_access.kernels)


def test_a_stage_is_drawn_into_color_and_depth_from_its_corners_vertex_and_index_buffers(tmp_path: Path):
    each_frame, ctx, states, render, depth = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)

    color_kernel, depth_kernel, _ = ctx.gpu_full_access.kernels[:3]
    assert color_kernel.arguments["color_attachment_formats"] == ["rgba16_float", "rgba8_unorm", "rgba16_float"]
    assert depth_kernel.arguments["color_attachment_formats"] == ["r32_float", "rgba16_float", "rgba16_float"]
    vertices, instances = geometry(ctx, "vertex")
    indices, editor_indices, *_ = geometry(ctx, "index")
    for kernel in (color_kernel, depth_kernel):
        binding, instance_rows = kernel.arguments["vertex_input"]
        assert instance_rows["input_rate"] == "instance", "then each instance's row"
        assert binding["stride"] == 4 * _native.DrawingTextures.FLOATS_PER_CORNER
        assert binding["attributes"][-1] == {"location": 6, "format": "rgba32_float", "offset": 56}, "the tangent closes each corner"
        (draw,) = kernel.draws
        assert draw["index_count"] == 6, "the floor is two triangles"
        assert draw["vertex_buffers"] == [vertices, instances] and draw["index_buffer"] is indices
        assert draw["extent"] == (64, 32)
        assert draw["depth_target"].format == "depth32_float"
        lit_by = (
            set()
            if kernel is color_kernel
            else {"records_before", "frame_before"}
        )
        assert set(draw["bindings"]) == {"records", "images", "clamped_images", "deformations", "face_points"} | {
            name for slot in range(CARD_IMAGE_SLOTS) for name in card_binding_names(slot)
        } | lit_by
        unpacked = struct.unpack(SCENE_RENDER_PUSH_CONSTANT_FORMAT, draw["push_constants"])
        near, far = unpacked[25], unpacked[26]
        assert 0 < near < far
    assert vertices.byte_size == 6 * binding["stride"]
    assert vertices.floats()[:4] == [-1.0, 0.0, -1.0, 0.0], "the first corner, of mesh 0"
    assert numpy.frombuffer(bytes(indices.data), dtype="<u4").tolist() == [0, 1, 2, 0, 2, 5], "sharing two vertices"
    assert bytes(editor_indices.data) == bytes(indices.data), "the editor view's, made with them"
    assert len(render.writes) == 1 and len(depth.writes) == 1
    assert ctx.ready_reports == 1


def test_a_stage_with_nothing_to_draw_draws_three_corners_the_vertex_stage_puts_behind_the_camera(
    tmp_path: Path,
):
    empty = tmp_path / "empty.usda"
    empty.write_text('#usda 1.0\n\ndef Xform "World"\n{\n}\n')
    each_frame, ctx, states, render, _ = a_scene_render()
    states.waiting.append(SceneState(str(empty)))
    each_frame(ctx)

    color_kernel, _, _ = ctx.gpu_full_access.kernels[:3]
    (draw,) = color_kernel.draws
    assert draw["index_count"] == 3
    corner_count = struct.unpack(SCENE_RENDER_PUSH_CONSTANT_FORMAT, draw["push_constants"])[-3]
    assert corner_count == 0, "the vertex stage draws no corner past the scene's"
    assert len(render.writes) == 1


def test_each_frame_reports_its_whole_time_and_each_drawn_parts_time(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    each_frame(ctx)
    assert [name for name, _ in ctx.timings] == ["whole frame"], (
        "a frame with nothing to draw reports its whole time alone"
    )

    ctx.timings.clear()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    first = [name for name, _ in ctx.timings]
    assert first == [
        "take_up", "cards", "view and index buffer", "frame passes", "gpu wait", "whole frame",
    ], "the engine measures the GPU's time on its passes"
    assert set(first) - {"whole frame"} <= set(SCENE_RENDER_TIMED_PARTS)
    assert ctx.blocks[-5:] == [
        *((part, ("whole frame",)) for part in ("take_up", "cards", "view and index buffer", "frame passes")),
        ("whole frame", ()),
    ], "each part is drawn inside the frame"
    assert all(milliseconds >= 0.0 for _, milliseconds in ctx.timings)

    ctx.timings.clear()
    each_frame(ctx)
    second = [name for name, _ in ctx.timings]
    assert second == [
        "cards", "view and index buffer", "frame passes", "gpu wait", "whole frame",
    ], "the scene is taken up once"
    assert set(second) - {"whole frame"} <= set(SCENE_RENDER_TIMED_PARTS)


def test_each_frame_draws_its_passes_in_one_batch(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    each_frame(ctx)

    color_kernel, depth_kernel, _, tone_map_kernel = ctx.gpu_full_access.kernels[:4]
    scan_kernel = kernel_labeled(ctx, "scene-render-occlusion-scan")
    smoothing_kernel = kernel_labeled(ctx, "scene-render-occlusion-smoothing")
    motion_kernel = kernel_labeled(ctx, "scene-render-motion")
    scene_linear_kernel = kernel_labeled(ctx, "scene-render-scene-linear")
    trace_kernel = kernel_labeled(ctx, "scene-render-reflections")
    reflections_smoothing_kernel = kernel_labeled(ctx, "scene-render-reflections-smoothing")
    assert ctx.gpu_limited_access.batches == [
        [depth_kernel, motion_kernel, scan_kernel, smoothing_kernel, color_kernel, matte_kernel(ctx), tone_map_kernel, scene_linear_kernel],
        [
            depth_kernel,
            motion_kernel,
            scan_kernel,
            smoothing_kernel,
            trace_kernel,
            reflections_smoothing_kernel,
            color_kernel,
            matte_kernel(ctx),
            tone_map_kernel,
            scene_linear_kernel,
        ],
    ], (
        "each frame hands the engine its depth and normals, occlusion, reflections from the "
        "second on, color and tone map passes as one batch"
    )


def test_a_frame_with_a_view_camera_reports_its_editor_view_time(tmp_path: Path):
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 3.0, 3.0), (0.0, 0.0, 0.0))
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)

    names = [name for name, _ in ctx.timings]
    assert names[-2:] == ["editor view", "whole frame"]


def test_the_depth_picture_is_drawn_into_its_own_target_and_handed_on_in_a_storage_texture(tmp_path: Path):
    each_frame, ctx, states, _, depth = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)

    _, depth_kernel, _ = ctx.gpu_full_access.kernels[:3]
    (draw,) = depth_kernel.draws
    drawn, _normals, _motion = draw["color_targets"]
    assert drawn.format == "r32_float" and "render_attachment" in drawn.usage
    # Copied out last, after the light the next frame's reflections read.
    copied_from, handed_on = ctx.gpu_limited_access.copies[-1]
    assert copied_from == drawn.surface_id
    assert handed_on.format == "r32_float"
    assert handed_on.usage == ["storage_binding", "texture_binding"], (
        "a render-attachment r32_float texture may have no layout another process can import"
    )
    assert len(depth.writes) == 1


def test_each_node_is_declared_by_the_import_path_it_is_defined_at():
    declared = tomllib.loads((Path(__file__).parents[1] / "pyproject.toml").read_text())["project"][
        "entry-points"
    ]["tatolab.nodes"]
    assert declared["SceneRender"] == f"{tatolab.scene.scene_render.__name__}:SceneRender"


def test_a_moved_prim_shows_in_the_next_frame_without_opening_the_stage_again(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    opened: "list[SceneState]" = []
    original = tatolab.scene.scene_render_opened_stage.OpenedStage.__init__

    def counting(self: Any, state: SceneState) -> None:
        opened.append(state)
        original(self, state)

    monkeypatch.setattr(tatolab.scene.scene_render_opened_stage.OpenedStage, "__init__", counting)
    each_frame, ctx, states, render, _ = a_scene_render()
    room = str(the_room(tmp_path))
    states.waiting.append(SceneState(room))
    each_frame(ctx)
    states.waiting.append(SceneState(room, THE_FLOOR_RAISED))
    each_frame(ctx)

    records, _ = uploaded(ctx, "rgba32_float", 4096)[:2]
    # The records texture's fourth texel is the floor's translation row.
    assert records.pixels[0, 3].tolist() == [0.0, 2.0, 0.0, 1.0]
    assert len(opened) == 1, "the override layer is replaced on the open stage"
    assert len(render.writes) == 2
    color_kernel, _, _ = ctx.gpu_full_access.kernels[:3]
    eyes = [
        struct.unpack(SCENE_RENDER_PUSH_CONSTANT_FORMAT, draw["push_constants"])[16:19]
        for draw in color_kernel.draws
    ]
    assert eyes[0] == eyes[1], "the framing camera stays put, so the raised floor shows raised"


def test_a_broken_override_layer_keeps_the_last_drawing_and_is_tried_once(tmp_path: Path):
    each_frame, ctx, states, render, _ = a_scene_render()
    room = str(the_room(tmp_path))
    states.waiting.append(SceneState(room))
    each_frame(ctx)
    states.waiting.append(SceneState(room, "#usda 1.0\nover \"World\" {"))
    each_frame(ctx)
    each_frame(ctx)

    assert len(ctx.not_ready) == 1 and "cannot open its scene" in ctx.not_ready[0]
    assert len(render.writes) == 3, "the stage it had is drawn on"


def test_a_scene_file_that_does_not_open_is_not_ready_saying_why(tmp_path: Path):
    each_frame, ctx, states, render, _ = a_scene_render()
    states.waiting.append(SceneState(str(tmp_path / "missing.usda")))
    each_frame(ctx)

    assert ctx.not_ready and "cannot open its scene" in ctx.not_ready[-1]
    assert render.writes == []


def test_a_moved_prim_writes_the_records_texture_alone_and_not_the_deformations(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    room = str(the_room(tmp_path))
    states.waiting.append(SceneState(room))
    each_frame(ctx)
    states.waiting.append(SceneState(room, THE_FLOOR_RAISED))
    each_frame(ctx)

    vertices, _ = geometry(ctx, "vertex")
    indices, *_ = geometry(ctx, "index")
    records, deformations = uploaded(ctx, "rgba32_float", 4096)[:2]
    assert not image_copy_draws(ctx), "the room reads no image, and a move uploads none"
    assert (vertices.writes, indices.writes, records.writes, deformations.writes) == (1, 1, 2, 1)
    assert (records.locks, deformations.locks) == (0, 0), (
        "each is filled through a pixel buffer the GPU copies in, never through its CPU door, which "
        "waits on the frame still on the GPU"
    )
    assert records.copied_from in ctx.gpu_limited_access.pixel_buffers


def test_the_meshes_in_the_vertex_buffer_are_named_by_their_paths_once_while_they_stay_the_same(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    room = the_room(tmp_path)
    states.waiting.append(SceneState(str(room)))
    each_frame(ctx)
    states.waiting.append(SceneState(str(room), THE_FLOOR_RAISED))
    each_frame(ctx)
    vertices, _ = geometry(ctx, "vertex")
    assert vertices.meshes_named == [{0: "/World/Floor"}], "a moved mesh keeps its name"

    renamed = tmp_path / "renamed.usda"
    renamed.write_text(room.read_text().replace('"Floor"', '"Ground"'))
    states.waiting.append(SceneState(str(renamed)))
    each_frame(ctx)
    vertices, _ = geometry(ctx, "vertex")
    assert vertices.meshes_named[-1] == {0: "/World/Ground"}


class DrawingRefused:
    """A stage that opens and follows, but whose drawing raises."""

    def __init__(self, stage: Any) -> None:
        self.stage = stage

    def __getattr__(self, name: str) -> Any:
        return getattr(self.stage, name)

    def drawing_textures(self, *told_apart: Any) -> Any:
        raise ValueError("the drawing is refused")


def test_a_new_scene_that_cannot_be_drawn_leaves_the_last_one_drawn_whole(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    original = tatolab.scene.scene_render_opened_stage.OpenedStage.__init__

    def refusing_the_second_room(self: Any, state: SceneState) -> None:
        original(self, state)
        if state.source.endswith("second.usda"):
            self.stage = DrawingRefused(self.stage)

    monkeypatch.setattr(tatolab.scene.scene_render_opened_stage.OpenedStage, "__init__", refusing_the_second_room)
    each_frame, ctx, states, render, _ = a_scene_render()
    first = str(the_room(tmp_path))
    second = tmp_path / "second.usda"
    second.write_text(A_ROOM_WITH_A_FLOOR_USDA)
    states.waiting.append(SceneState(first))
    each_frame(ctx)
    # Raised, the floor is drawn moved inside the framing its first drawing set.
    states.waiting.append(SceneState(first, THE_FLOOR_RAISED))
    each_frame(ctx)
    states.waiting.append(SceneState(str(second)))
    each_frame(ctx)

    assert ctx.not_ready and "the drawing is refused" in ctx.not_ready[-1]
    color_kernel, _, _ = ctx.gpu_full_access.kernels[:3]
    _, raised_draw, refused_draw = color_kernel.draws
    assert refused_draw["bindings"] == raised_draw["bindings"]
    assert refused_draw["push_constants"] == raised_draw["push_constants"], (
        "the raised floor is drawn on, framed as it was"
    )
    assert len(render.writes) == 3


SLANG_FIELD_FORMATS = {"float4": "4f", "float3": "3f", "float": "f", "uint": "I"}


def test_the_push_constant_block_packs_the_fields_the_shaders_declare():
    declared = re.search(r"struct SceneRenderPushConstants \{(.*?)\};", SCENE_RENDER_VERTEX_SLANG, re.S)
    assert declared is not None
    fields = re.findall(r"^\s*(\w+) \w+;", declared.group(1), re.M)
    packed = "<" + "".join(SLANG_FIELD_FORMATS[field] for field in fields)
    assert struct.calcsize(packed) == struct.calcsize(SCENE_RENDER_PUSH_CONSTANT_FORMAT)
    assert re.sub(r"(\d*)(\w)", lambda m: m.group(2) * int(m.group(1) or 1), packed) == re.sub(
        r"(\d*)(\w)", lambda m: m.group(2) * int(m.group(1) or 1), SCENE_RENDER_PUSH_CONSTANT_FORMAT
    )


def test_the_shaders_read_the_layout_the_wheel_writes():
    for name in (
        "DATA_TEXTURE_WIDTH",
        "TEXELS_PER_MESH",
        "TEXELS_PER_MATERIAL_INPUT",
        "TEXELS_PER_MATERIAL",
        "TEXELS_PER_LIGHT",
    ):
        value = getattr(_native.DrawingTextures, name)
        assert f"static const uint {name} = {value};" in SCENE_RENDER_VERTEX_SLANG


def refusing_to_draw_second_usda(monkeypatch: pytest.MonkeyPatch) -> None:
    original = tatolab.scene.scene_render_opened_stage.OpenedStage.__init__

    def refusing_the_second_room(self: Any, state: SceneState) -> None:
        original(self, state)
        if state.source.endswith("second.usda"):
            self.stage = DrawingRefused(self.stage)

    monkeypatch.setattr(tatolab.scene.scene_render_opened_stage.OpenedStage, "__init__", refusing_the_second_room)


def test_coming_back_to_the_scene_drawn_last_is_ready_again(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    refusing_to_draw_second_usda(monkeypatch)
    each_frame, ctx, states, _, _ = a_scene_render()
    first = SceneState(str(the_room(tmp_path)))
    second = tmp_path / "second.usda"
    second.write_text(A_ROOM_WITH_A_FLOOR_USDA)
    states.waiting.extend([first, SceneState(str(second)), first])
    for _ in range(3):
        each_frame(ctx)

    assert len(ctx.not_ready) == 1
    assert ctx.ready_reports == 2, "ready at first, and again once the first scene is back"


def a_crowd_of_triangles(count: int) -> str:
    """An override layer adding a mesh of `count` separate triangles to the room."""
    points = ", ".join(f"({index}, 0, 0), ({index}, 1, 0), ({index + 1}, 0, 0)" for index in range(count))
    return f"""#usda 1.0

over "World"
{{
    def Mesh "Crowd"
    {{
        point3f[] points = [{points}]
        int[] faceVertexCounts = [{", ".join(["3"] * count)}]
        int[] faceVertexIndices = [{", ".join(str(index) for index in range(3 * count))}]
    }}
}}
"""


def test_a_geometry_buffer_the_gpu_refuses_leaves_the_last_drawing_drawn_from_the_buffers_it_holds(
    tmp_path: Path,
):
    each_frame, ctx, states, render, _ = a_scene_render()
    room = str(the_room(tmp_path))
    states.waiting.append(SceneState(room))
    each_frame(ctx)
    held_vertices, instances = geometry(ctx, "vertex")
    ctx.gpu_limited_access.refusing = "geometry"
    # More corners than the vertex buffer held: the buffer made for them is refused.
    states.waiting.append(SceneState(room, a_crowd_of_triangles(4)))
    each_frame(ctx)

    assert ctx.not_ready and "refused" in ctx.not_ready[-1]
    assert len(render.writes) == 2, "the node keeps drawing"
    draws = ctx.gpu_full_access.kernels[0].draws
    assert draws[-1]["vertex_buffers"] == [held_vertices, instances] and draws[-1]["index_count"] == 6
    assert held_vertices.floats()[:4] == [-1.0, 0.0, -1.0, 0.0], "it still holds the floor"
    assert draws[-1]["push_constants"] == draws[0]["push_constants"]


def test_an_index_buffer_the_gpu_refuses_leaves_the_last_drawing_drawn_from_the_buffers_it_holds(
    tmp_path: Path,
):
    each_frame, ctx, states, render, _ = a_scene_render()
    room = str(the_room(tmp_path))
    states.waiting.append(SceneState(room))
    each_frame(ctx)
    held_indices, *_ = geometry(ctx, "index")
    ctx.gpu_limited_access.refusing = "index"
    states.waiting.append(SceneState(room, a_crowd_of_triangles(4)))
    each_frame(ctx)

    assert ctx.not_ready and "refused" in ctx.not_ready[-1]
    assert len(render.writes) == 2, "the node keeps drawing"
    draws = ctx.gpu_full_access.kernels[0].draws
    assert draws[-1]["index_buffer"] is held_indices and draws[-1]["index_count"] == 6
    assert numpy.frombuffer(bytes(held_indices.data), dtype="<u4").tolist() == [0, 1, 2, 0, 2, 5]


class TallerRecords:
    """A drawing whose records texture is a row taller than its own."""

    def __init__(self, textures: Any) -> None:
        self.textures = textures

    def __getattr__(self, name: str) -> Any:
        return getattr(self.textures, name)

    @property
    def record_rows(self) -> int:
        return self.textures.record_rows + 1

    @property
    def records(self) -> bytes:
        row = _native.DrawingTextures.DATA_TEXTURE_WIDTH * 4 * 4
        return self.textures.records + bytes(row)


@pytest.fixture
def meshes_of_taller_records_are_named(monkeypatch: pytest.MonkeyPatch) -> None:
    """The scene's own Rust reads the meshes of `TallerRecords` from the drawing it stands over."""
    laid_out = _native.meshes_laid_out
    monkeypatch.setattr(
        _native, "meshes_laid_out", lambda *drawings: laid_out(*(getattr(one, "textures", one) for one in drawings))
    )


class StageWithTallerRecords:
    def __init__(self, stage: Any) -> None:
        self.stage = stage

    def __getattr__(self, name: str) -> Any:
        return getattr(self.stage, name)

    def drawing_textures(self, *told_apart: Any) -> Any:
        return TallerRecords(self.stage.drawing_textures(*told_apart))


@pytest.mark.usefixtures("meshes_of_taller_records_are_named")
def test_a_texture_the_gpu_refuses_leaves_the_last_drawing_drawn_from_textures_it_holds(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    each_frame, ctx, states, render, _ = a_scene_render()
    room = str(the_room(tmp_path))
    states.waiting.append(SceneState(room))
    each_frame(ctx)
    held_records, _ = uploaded(ctx, "rgba32_float", 4096)[:2]
    # Records a row taller than the texture held: the texture replaced is refused.
    original = tatolab.scene.scene_render_opened_stage.OpenedStage.follow

    def following_with_taller_records(self: Any, state: SceneState) -> None:
        original(self, state)
        if not isinstance(self.stage, StageWithTallerRecords):
            self.stage = StageWithTallerRecords(self.stage)

    monkeypatch.setattr(tatolab.scene.scene_render_opened_stage.OpenedStage, "follow", following_with_taller_records)
    ctx.gpu_limited_access.refusing = "rgba32_float"
    states.waiting.append(SceneState(room, THE_FLOOR_RAISED_AND_PAINTED))
    each_frame(ctx)

    assert ctx.not_ready and "refused" in ctx.not_ready[-1]
    assert len(render.writes) == 2, "the node keeps drawing"
    draws = ctx.gpu_full_access.kernels[0].draws
    bound = draws[-1]["bindings"].values()
    assert all(not texture.closed for each in bound for texture in (each if isinstance(each, list) else [each]))
    assert draws[-1]["bindings"]["records"] is not held_records, "the closed texture is not handed out again"
    assert draws[-1]["push_constants"] == draws[0]["push_constants"]


@pytest.mark.usefixtures("meshes_of_taller_records_are_named")
def test_a_drawing_whose_fill_is_dropped_is_written_again_when_the_state_drawn_before_comes_back(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    each_frame, ctx, states, render, _ = a_scene_render()
    room = str(the_room(tmp_path))
    states.waiting.append(SceneState(room))
    each_frame(ctx)
    # The raised floor's records are a row taller: its records texture replaces the one held.
    original = tatolab.scene.scene_render_opened_stage.OpenedStage.follow

    def following_with_taller_records_while_raised(self: Any, state: SceneState) -> None:
        original(self, state)
        stage = getattr(self.stage, "stage", self.stage)
        self.stage = StageWithTallerRecords(stage) if state.overrides == THE_FLOOR_RAISED else stage

    monkeypatch.setattr(
        tatolab.scene.scene_render_opened_stage.OpenedStage, "follow", following_with_taller_records_while_raised
    )
    ctx.gpu_limited_access.refusing = "fill past the budget"
    states.waiting.append(SceneState(room, THE_FLOOR_RAISED))
    with pytest.raises(FrameDroppedStandIn):
        each_frame(ctx)

    states.waiting.append(SceneState(room))
    each_frame(ctx)

    assert len(render.writes) == 2, "the node keeps drawing"
    draws = ctx.gpu_full_access.kernels[0].draws
    bound = draws[-1]["bindings"].values()
    assert all(not texture.closed for each in bound for texture in (each if isinstance(each, list) else [each]))
    assert draws[-1]["bindings"]["records"].height == draws[0]["bindings"]["records"].height
    assert draws[-1]["push_constants"] == draws[0]["push_constants"]


def test_a_drawing_the_gpu_refuses_leaves_the_editor_view_placing_prims_where_the_last_one_drew_them(
    tmp_path: Path,
):
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 3.0, 3.0), (0.0, 0.0, 0.0))
    editor.view_prim.value = "/World/Floor"
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    room = str(the_room(tmp_path))
    states.waiting.append(SceneState(room))
    each_frame(ctx)
    ctx.gpu_limited_access.refusing = "geometry"
    raised_floor_and_a_crowd = THE_FLOOR_RAISED + a_crowd_of_triangles(4).replace("#usda 1.0\n", "")
    states.waiting.append(SceneState(room, raised_floor_and_a_crowd))
    each_frame(ctx)

    assert ctx.not_ready and "refused" in ctx.not_ready[-1]
    assert ctx.contents_reports[-1][0]["properties"]["shown"]["pivot"] == [0.0, 0.0, 0.0]


def test_an_exposure_past_what_a_float_holds_draws_as_the_brightest(tmp_path: Path):
    each_frame, ctx, states, render, _ = a_scene_render(exposure=1e40)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)

    assert len(render.writes) == 1


def test_depth_targets_the_gpu_refuses_at_a_new_size_leave_the_old_pair_and_are_tried_again(tmp_path: Path):
    width = ValueInput(64)
    each_frame, ctx, states, render, _ = a_scene_render(width=width)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    (old_attachment,) = uploaded(ctx, "depth32_float", 64)
    (old_drawn,) = uploaded(ctx, "r32_float", 64)

    width.value = 128
    ctx.gpu_limited_access.refusing = "r32_float"
    each_frame(ctx)
    refused_frame_writes = len(render.writes)
    (new_attachment_refused,) = uploaded(ctx, "depth32_float", 128)
    each_frame(ctx)

    assert refused_frame_writes == 1, "the refused frame draws nothing"
    assert ctx.not_ready and "128x32" in ctx.not_ready[-1]
    assert new_attachment_refused.closed, "the attachment acquired before the refusal is let go"
    assert len(render.writes) == 2, "the next frame draws at the new size"
    assert old_attachment.closed and old_drawn.closed
    assert [texture.closed for texture in uploaded(ctx, "r32_float", 128)] == [False]
    assert ctx.ready_reports == 2, "ready again once it draws"


class RecordingStage:
    """A stage that records what it is driven to and let go of, passing each call on."""

    def __init__(self, stage: Any) -> None:
        self.stage = stage
        self.calls: "list[tuple[str, ...]]" = []

    def replace_overrides(self, overrides: str) -> None:
        self.calls.append(("replace_overrides",))
        self.stage.replace_overrides(overrides)

    def move_by_overrides(self, overrides: str) -> bool:
        moved = self.stage.move_by_overrides(overrides)
        if moved:
            self.calls.append(("move_by_overrides",))
        return moved

    def drive(self, prim: str, attribute: str, value: float) -> None:
        self.calls.append(("drive", prim, attribute))
        self.stage.drive(prim, attribute, value)

    def stop_driving(self, prim: str, attribute: str) -> None:
        self.calls.append(("stop_driving", prim, attribute))
        self.stage.stop_driving(prim, attribute)


@pytest.mark.parametrize(
    ("overrides", "calls"),
    [
        pytest.param(
            THE_FLOOR_RAISED_AND_PAINTED,
            [("replace_overrides",), ("stop_driving", "/World/Floor", "glow"), ("drive", "/World/Floor", "glow")],
            id="each driven again over a layer that does more than move prims",
        ),
        pytest.param(THE_FLOOR_RAISED, [("move_by_overrides",)], id="each left driven by one that only moves prims"),
    ],
)
def test_a_new_override_layer_keeps_each_driven_value(
    tmp_path: Path, overrides: str, calls: "list[tuple[str, ...]]"
):
    room = str(the_room(tmp_path))
    driven = driving("/World/Floor", ("glow", 0.5))
    opened = tatolab.scene.scene_render_opened_stage.OpenedStage(SceneState(room, "", driven))
    opened.follow(SceneState(room, "", driven))
    stage = opened.stage
    recording = RecordingStage(stage)
    opened.stage = recording

    opened.follow(SceneState(room, overrides, driven))

    assert recording.calls == calls
    assert opened.state == SceneState(room, overrides, driven)
    assert stage.driven_value_of("/World/Floor", "glow") == 0.5


def pixel_through(row: "dict[str, Any]", point: "tuple[float, float, float]") -> "tuple[float, float]":
    """The pixel of the editor view `point` is drawn at, as Studio reads it off the reported
    matrices: Vulkan's clip space, y pointing down, scaled to the view's size."""
    properties = row["properties"]
    view = numpy.array(properties["view"]).reshape(4, 4)
    projection = numpy.array(properties["projection"]).reshape(4, 4)
    clip = projection @ view @ numpy.array([*point, 1.0])
    x, y = clip[0] / clip[3], clip[1] / clip[3]
    return ((x + 1) / 2 * properties["width"], (y + 1) / 2 * properties["height"])


def test_the_scene_render_declares_a_view_camera_a_pick_and_an_editor_view():
    declared: "dict[str, Any]" = {member.port: member.pin_declaration for member in SceneRender.members}

    assert {"view_camera", "view_field_of_view", "view_width", "view_height", "pick_at", "view_prim", "view_copy", "editor_view"} <= set(declared)
    assert declared["view_camera"]["may_be_unset"] is True
    assert declared["pick_at"]["may_be_unset"] is True
    assert declared["view_prim"]["may_be_unset"] is True


def test_without_a_view_camera_no_editor_view_is_drawn_or_reported(tmp_path: Path):
    editor = EditorViewInputs()
    each_frame, ctx, states, render, _ = a_scene_render(editor=editor)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    each_frame(ctx)

    color_kernel, _, _ = ctx.gpu_full_access.kernels[:3]
    assert len(color_kernel.draws) == 2 and len(render.writes) == 2
    assert editor.editor_view.writes == []
    assert ctx.contents_reports == [], "nothing was reported, so there is nothing to take away"


def test_a_view_camera_draws_the_editor_view_from_it_and_leaves_render_as_it_was(tmp_path: Path):
    editor = EditorViewInputs()
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    editor.camera.value = a_camera_at((0.0, 3.0, 3.0), (0.0, 0.0, 0.0))
    each_frame(ctx)

    color_kernel, depth_kernel, _ = ctx.gpu_full_access.kernels[:3]
    without, with_render, with_editor = color_kernel.draws
    assert with_render["push_constants"] == without["push_constants"], "render keeps the stage's view"
    assert with_render["extent"] == (64, 32) and with_editor["extent"] == (48, 36)
    assert with_editor["push_constants"] != without["push_constants"]
    assert with_editor["depth_target"].format == "depth32_float"
    assert (with_editor["depth_target"].width, with_editor["depth_target"].height) == (48, 36)
    assert len(depth_kernel.draws) == 2, "depth is drawn from the stage's view alone"
    assert len(editor.editor_view.writes) == 1
    ((row,),) = ctx.contents_reports
    assert row["path"] == "/EditorView" and row["kind"] == "EditorView"
    assert "picked" not in row["properties"]


def test_the_reported_matrices_put_a_point_at_the_pixel_the_shader_draws_it_at(tmp_path: Path):
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((1.0, 2.5, 3.0), (0.2, 0.0, -0.1))
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)

    color_kernel, _, _ = ctx.gpu_full_access.kernels[:3]
    unpacked = struct.unpack(SCENE_RENDER_PUSH_CONSTANT_FORMAT, color_kernel.draws[-1]["push_constants"])
    columns = numpy.array(unpacked[:16]).reshape(4, 4)
    ((row,),) = ctx.contents_reports
    for point in [(0.0, 0.0, 0.0), (1.0, 0.0, -1.0), (-0.5, 0.0, 0.75)]:
        clip = columns @ numpy.array([*point, 1.0])
        drawn = ((clip[0] / clip[3] + 1) / 2 * 48, (clip[1] / clip[3] + 1) / 2 * 36)
        assert numpy.allclose(pixel_through(row, point), drawn, atol=1e-3), point


def test_a_pick_on_the_floor_names_it_with_its_pivot_and_a_pick_beside_it_names_none(tmp_path: Path):
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 3.0, 3.0), (0.0, 0.0, 0.0))
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    ((row,),) = ctx.contents_reports
    pivot_pixel = pixel_through(row, (0.0, 0.0, 0.0))
    assert numpy.allclose(pivot_pixel, (24.0, 18.0), atol=1e-6), "the camera looks at the floor's pivot"

    *_, pick_kernel = ctx.gpu_full_access.kernels[:3]
    assert pick_kernel.arguments["color_attachment_formats"] == ["rgba32_float"]
    assert "discard_what_is_not_drawn(fragment)" in pick_kernel.arguments["fragment_source"], (
        "the pick pass drops what the color pass drops"
    )
    pick_kernel.painting = (1.0, 0.0, 0.0, 0.0)  # the floor, mesh 0, drawn over the whole view
    editor.pick_at.value = Vector3(*pivot_pixel, 1)
    each_frame(ctx)
    (draw,) = pick_kernel.draws
    color_kernel, _, _ = ctx.gpu_full_access.kernels[:3]
    assert draw["push_constants"] == color_kernel.draws[-1]["push_constants"], "drawn as the editor view is"
    assert draw["extent"] == (48, 36)
    picked = ctx.contents_reports[-1][0]["properties"]["picked"]
    assert picked == {
        "request": 1.0,
        "path": "/World/Floor",
        "pivot": [0.0, 0.0, 0.0],
        "axes": [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    }

    pick_kernel.painting = (0.0, 0.0, 0.0, 0.0)  # nothing drawn there
    editor.pick_at.value = Vector3(1.0, 1.0, 2)
    each_frame(ctx)
    picked = ctx.contents_reports[-1][0]["properties"]["picked"]
    assert picked == {"request": 2.0, "path": None, "pivot": None, "axes": None}


def test_a_picked_prim_moved_by_its_scene_reports_its_new_pivot(tmp_path: Path):
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 3.0, 3.0), (0.0, 0.0, 0.0))
    editor.pick_at.value = Vector3(24.0, 18.0, 7)
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    ctx.gpu_full_access.kernels[2].painting = (1.0, 0.0, 0.0, 0.0)
    room = str(the_room(tmp_path))
    states.waiting.append(SceneState(room))
    each_frame(ctx)
    states.waiting.append(SceneState(room, THE_FLOOR_RAISED))
    each_frame(ctx)

    picked = ctx.contents_reports[-1][0]["properties"]["picked"]
    assert picked["request"] == 7.0 and picked["path"] == "/World/Floor"
    assert picked["pivot"] == [0.0, 2.0, 0.0], "the pick is kept and its pivot follows the prim"


def test_the_prim_view_prim_names_is_reported_with_its_pivot_and_axes_and_a_prim_with_no_transform_with_none(
    tmp_path: Path,
):
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 3.0, 3.0), (0.0, 0.0, 0.0))
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    room = str(the_room(tmp_path))
    states.waiting.append(SceneState(room))
    each_frame(ctx)
    assert "shown" not in ctx.contents_reports[-1][0]["properties"]

    editor.view_prim.value = "/World/Floor"
    states.waiting.append(SceneState(room, THE_FLOOR_RAISED))
    each_frame(ctx)
    properties = ctx.contents_reports[-1][0]["properties"]
    assert "picked" not in properties, "nothing was picked; the prim is named"
    assert properties["shown"] == {
        "path": "/World/Floor",
        "pivot": [0.0, 2.0, 0.0],
        "axes": [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    }

    editor.view_prim.value = "/World"
    each_frame(ctx)
    assert ctx.contents_reports[-1][0]["properties"]["shown"] == {
        "path": "/World",
        "pivot": [0.0, 0.0, 0.0],
        "axes": [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    }, "an Xform with no mesh of its own has a gizmo too"

    states.waiting.append(SceneState(room, THE_FLOOR_RAISED + '\ndef Scope "Looks"\n{\n}\n'))
    for prim in ("/Looks", "/Nowhere"):
        editor.view_prim.value = prim
        each_frame(ctx)
        assert ctx.contents_reports[-1][0]["properties"]["shown"] == {"path": prim, "pivot": None, "axes": None}


def test_letting_go_of_the_view_camera_takes_the_report_away(tmp_path: Path):
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 3.0, 3.0), (0.0, 0.0, 0.0))
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    each_frame(ctx)
    editor.camera.value = None
    each_frame(ctx)
    each_frame(ctx)

    assert len(ctx.contents_reports) == 2, "the same row is reported once"
    assert ctx.contents_reports[-1] is None
    assert len(editor.editor_view.writes) == 2


def test_an_editor_view_depth_target_the_gpu_refuses_skips_that_view_alone(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    warned: "list[str]" = []
    monkeypatch.setattr(tatolab.scene.scene_render.log, "warning", lambda message, **attrs: warned.append(message))
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 3.0, 3.0), (0.0, 0.0, 0.0))
    each_frame, ctx, states, render, _ = a_scene_render(editor=editor)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    editor.width.value = 50
    ctx.gpu_limited_access.refusing = "depth32_float"
    each_frame(ctx)

    assert len(render.writes) == 2 and len(editor.editor_view.writes) == 1
    assert ctx.not_ready == [], "the project's own pictures are still drawn"
    assert warned == ["Scene Render cannot draw its editor view at 50x36: the GPU refused a depth32_float texture"]
    each_frame(ctx)
    assert len(editor.editor_view.writes) == 2, "the next frame tries again"


def test_a_pick_reads_the_mesh_drawn_at_its_pixel_and_draws_once_for_each_new_pick(tmp_path: Path):
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 3.0, 3.0), (0.0, 0.0, 0.0))
    editor.pick_at.value = Vector3(40.9, 30.2, 3)
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    *_, pick_kernel = ctx.gpu_full_access.kernels[:3]
    original_draw = pick_kernel.draw

    def drawing_the_floor_at_one_pixel(**arguments: Any) -> None:
        original_draw(**arguments)
        (target,) = arguments["color_targets"]
        target.pixels[:] = 0.0
        target.pixels[30, 40] = 1.0

    pick_kernel.draw = drawing_the_floor_at_one_pixel
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    each_frame(ctx)

    assert len(pick_kernel.draws) == 1, "a pick already taken is not drawn again"
    picked = ctx.contents_reports[-1][0]["properties"]["picked"]
    assert picked["path"] == "/World/Floor" and picked["request"] == 3.0


def test_letting_go_of_the_view_camera_takes_the_report_away_on_a_frame_that_cannot_draw(tmp_path: Path):
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 3.0, 3.0), (0.0, 0.0, 0.0))
    width = ValueInput(64)
    each_frame, ctx, states, _, _ = a_scene_render(width=width, editor=editor)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    editor.camera.value = None
    width.value = 65
    ctx.gpu_limited_access.refusing = "depth32_float"
    each_frame(ctx)

    assert ctx.not_ready, "the frame could not draw"
    assert ctx.contents_reports[-1] is None


def test_the_finish_inputs_mark_the_value_that_turns_each_off():
    off = {
        port["name"]: port.get("pin_declaration", {}).get("annotations", {}).get("finish_off")
        for port in SceneRender.__tatolab_node_input_ports__
    }
    assert {name: value for name, value in off.items() if value is not None} == {
        "ambient_occlusion": False,
        "reflections": False,
        "bounced_light": False,
        "shadows": False,
        "anti_aliasing": False,
        "light_wrap": 0.0,
        "haze": 0.0,
    }
