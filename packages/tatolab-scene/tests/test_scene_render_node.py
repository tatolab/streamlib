# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene Render node opens the stage a Scene node sends, uploads its drawing, draws it into its
colour and depth pictures every frame, follows a moved prim on the open stage without opening it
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
from tatolab.scene import SceneRender, SceneState, _native
from tatolab.stream import Transform, Vector3
from tatolab.scene.scene_render_shaders import (
    CARD_IMAGE_SLOTS,
    card_binding_names,
    pack_card_slots,
    SCENE_RENDER_PUSH_CONSTANT_FORMAT,
    SCENE_RENDER_VERTEX_SLANG,
)

A_ROOM_WITH_A_FLOOR_USDA = """#usda 1.0
(
    upAxis = "Y"
)

def Xform "World"
{
    def Mesh "Floor"
    {
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
        point3f[] points = [(-1, 0, -1), (1, 0, -1), (1, 0, 1), (-1, 0, 1)]
    }
}
"""

THE_FLOOR_RAISED = """#usda 1.0

over "World"
{
    over "Floor"
    {
        double3 xformOp:translate = (0, 2, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }
}
"""


class ValueInput:
    def __init__(self, value: Any) -> None:
        self.value = value

    def get(self) -> Any:
        return self.value


class StatesArriving:
    """A Scene Render's `scene` pin: each read hands on the next state that arrived."""

    def __init__(self) -> None:
        self.waiting: "list[Any]" = []

    def read(self) -> Any:
        return self.waiting.pop(0) if self.waiting else None


class RecordingOutputPin:
    def __init__(self) -> None:
        self.writes: "list[Any]" = []

    def write(self, value: Any, timestamp_ns: "int | None" = None, **keywords: Any) -> None:
        del timestamp_ns, keywords
        self.writes.append(value)


class TextureStandIn:
    """A texture whose pixels are a numpy array, as `as_numpy` hands them over."""

    DTYPES = {"rgba32_float": numpy.float32, "rgba8_unorm": numpy.uint8, "r32_float": numpy.float32}

    def __init__(self, width: int, height: int, texture_format: str, usage: "list[str]") -> None:
        self.width, self.height, self.format, self.usage = width, height, texture_format, usage
        # A one-channel texture reads as rows of single numbers, as the runtime hands it over.
        shape = (height, width) if texture_format == "r32_float" else (height, width, 4)
        self.pixels = numpy.zeros(shape, self.DTYPES.get(texture_format, numpy.float32))
        self.locked_for_writing = False
        self.locked = False
        self.writes = 0
        self.closed = False
        self.surface_id = f"{texture_format}-{width}x{height}"

    def lock(self, read_only: bool = True) -> None:
        self.locked, self.locked_for_writing = True, not read_only
        self.writes += 0 if read_only else 1

    def as_numpy(self) -> Any:
        assert self.locked
        return self.pixels

    def unlock(self) -> None:
        self.locked = self.locked_for_writing = False

    def close(self) -> None:
        self.closed = True


class GeometryBufferStandIn:
    """A geometry buffer whose bytes are kept, counting each time they are written."""

    def __init__(self, data: bytes, usage: "list[str]") -> None:
        self.data, self.usage = bytearray(data), usage
        self.writes = 1

    @property
    def byte_size(self) -> int:
        return len(self.data)

    def write(self, data: bytes, offset: int = 0) -> None:
        assert offset + len(data) <= len(self.data)
        self.data[offset : offset + len(data)] = data
        self.writes += 1

    def floats(self) -> "list[float]":
        return numpy.frombuffer(bytes(self.data), dtype="<f4").tolist()


class GpuStandIn:
    def __init__(self) -> None:
        self.acquired: "list[TextureStandIn]" = []
        self.buffers: "list[GeometryBufferStandIn]" = []
        self.copies: "list[tuple[str, TextureStandIn]]" = []
        # A texture format the GPU refuses to allocate once, as when memory runs short, or
        # `"geometry"` for the next geometry buffer, or `"copy"` for the next copy.
        self.refusing: "str | None" = None

    def create_geometry_buffer(self, data: bytes, usage: "list[str]") -> GeometryBufferStandIn:
        if self.refusing == "geometry":
            self.refusing = None
            raise RuntimeError("the GPU refused a geometry buffer")
        buffer = GeometryBufferStandIn(data, usage)
        self.buffers.append(buffer)
        return buffer

    def copy_surface_to_surface(self, source_surface_id: str, destination: TextureStandIn) -> None:
        if self.refusing == "copy":
            self.refusing = None
            raise RuntimeError("the GPU refused a copy")
        self.copies.append((source_surface_id, destination))

    def acquire_texture(self, width: int, height: int, texture_format: str, usage: "list[str]") -> TextureStandIn:
        if texture_format == self.refusing:
            self.refusing = None
            raise RuntimeError(f"the GPU refused a {texture_format} texture")
        texture = TextureStandIn(width, height, texture_format, usage)
        self.acquired.append(texture)
        return texture

    def acquire_texture_from_node_output_pool(
        self, pool_key: str, depth: int, width: int, height: int, texture_format: str, usage: "list[str]"
    ) -> TextureStandIn:
        del pool_key, depth
        return TextureStandIn(width, height, texture_format, usage)


class RecordingKernel:
    """A kernel that records each draw, and paints its colour target with `painting` when one
    is given, as the GPU draws the pass."""

    def __init__(self, arguments: "dict[str, Any]") -> None:
        self.arguments = arguments
        self.draws: "list[dict[str, Any]]" = []
        self.painting: "float | None" = None

    def draw(self, **arguments: Any) -> None:
        self.draws.append(arguments)
        if self.painting is not None:
            (target,) = arguments["color_targets"]
            target.pixels[:] = self.painting


class FullGpuStandIn:
    def __init__(self) -> None:
        self.kernels: "list[RecordingKernel]" = []

    def create_graphics_kernel(self, **arguments: Any) -> RecordingKernel:
        kernel = RecordingKernel(arguments)
        self.kernels.append(kernel)
        return kernel


class ContextStandIn:
    def __init__(self) -> None:
        self.gpu_full_access = FullGpuStandIn()
        self.gpu_limited_access = GpuStandIn()
        self.not_ready: "list[str]" = []
        self.ready_reports = 0
        self.time = 0
        self.contents_reports: "list[Any]" = []

    def report_not_ready(self, reason: str, **keywords: Any) -> None:
        del keywords
        self.not_ready.append(reason)

    def report_ready(self) -> None:
        self.ready_reports += 1

    def report_contents(self, rows: Any) -> None:
        self.contents_reports.append(rows)


class EditorViewInputs:
    """A Scene Render's view camera and pick, as Studio sets them live, and its editor view."""

    def __init__(self) -> None:
        self.camera = ValueInput(None)
        self.field_of_view = ValueInput(40.0)
        self.width = ValueInput(48)
        self.height = ValueInput(36)
        self.pick_at = ValueInput(None)
        self.view_prim = ValueInput(None)
        self.editor_view = RecordingOutputPin()


def a_scene_render(
    exposure: float = 1.0,
    width: "ValueInput | None" = None,
    editor: "EditorViewInputs | None" = None,
    cards: "ValueInput | None" = None,
) -> "tuple[Any, ContextStandIn, StatesArriving, RecordingOutputPin, RecordingOutputPin]":
    ctx, states, render, depth = ContextStandIn(), StatesArriving(), RecordingOutputPin(), RecordingOutputPin()
    editor = editor or EditorViewInputs()
    each_frame = SceneRender.__wrapped__(
        scene=states,
        width=width or ValueInput(64),
        height=ValueInput(32),
        exposure=ValueInput(exposure),
        view_camera=editor.camera,
        view_field_of_view=editor.field_of_view,
        view_width=editor.width,
        view_height=editor.height,
        pick_at=editor.pick_at,
        view_prim=editor.view_prim,
        cards=cards or ValueInput([]),
        render=render,
        depth=depth,
        editor_view=editor.editor_view,
        ctx=ctx,
    )
    return each_frame, ctx, states, render, depth


def the_room(tmp_path: Path) -> Path:
    room = tmp_path / "room.usda"
    room.write_text(A_ROOM_WITH_A_FLOOR_USDA)
    return room


def uploaded(ctx: ContextStandIn, texture_format: str, width: int) -> "list[TextureStandIn]":
    return [
        texture
        for texture in ctx.gpu_limited_access.acquired
        if texture.format == texture_format and texture.width == width
    ]


def test_the_scene_render_declares_a_scene_input_and_a_render_and_a_depth_picture():
    declared: "dict[str, Any]" = {member.port: member.pin_declaration for member in SceneRender.members}

    assert {"scene", "width", "height", "exposure", "render", "depth"} <= set(declared)


def test_a_scene_render_without_a_stage_is_not_ready_and_draws_nothing():
    each_frame, ctx, _, render, _ = a_scene_render()
    each_frame(ctx)

    assert ctx.not_ready and "link a Scene node's `stage`" in ctx.not_ready[-1]
    assert render.writes == []
    assert all(not kernel.draws for kernel in ctx.gpu_full_access.kernels)


def geometry(ctx: ContextStandIn, usage: str) -> "list[GeometryBufferStandIn]":
    return [buffer for buffer in ctx.gpu_limited_access.buffers if buffer.usage == [usage]]


def test_a_stage_is_drawn_into_colour_and_depth_from_its_corners_vertex_and_index_buffers(tmp_path: Path):
    each_frame, ctx, states, render, depth = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)

    colour_kernel, depth_kernel, _ = ctx.gpu_full_access.kernels
    assert colour_kernel.arguments["color_attachment_formats"] == ["rgba8_unorm"]
    assert depth_kernel.arguments["color_attachment_formats"] == ["r32_float"]
    (vertices,) = geometry(ctx, "vertex")
    (indices,) = geometry(ctx, "index")
    for kernel in (colour_kernel, depth_kernel):
        (stride,) = [binding["stride"] for binding in kernel.arguments["vertex_input"]]
        assert stride == 4 * _native.DrawingTextures.FLOATS_PER_CORNER
        (draw,) = kernel.draws
        assert draw["index_count"] == 6, "the floor is two triangles"
        assert draw["vertex_buffers"] == [vertices] and draw["index_buffer"] is indices
        assert draw["extent"] == (64, 32)
        assert draw["depth_target"].format == "depth32_float"
        assert set(draw["bindings"]) == {"records", "atlas"} | {
            name for slot in range(CARD_IMAGE_SLOTS) for name in card_binding_names(slot)
        }
        unpacked = struct.unpack(SCENE_RENDER_PUSH_CONSTANT_FORMAT, draw["push_constants"])
        near, far = unpacked[25], unpacked[26]
        assert 0 < near < far
    assert vertices.byte_size == 6 * stride
    assert vertices.floats()[:4] == [-1.0, 0.0, -1.0, 0.0], "the first corner, of mesh 0"
    assert numpy.frombuffer(bytes(indices.data), dtype="<u4").tolist() == list(range(6))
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

    colour_kernel, _, _ = ctx.gpu_full_access.kernels
    (draw,) = colour_kernel.draws
    assert draw["index_count"] == 3
    corner_count = struct.unpack(SCENE_RENDER_PUSH_CONSTANT_FORMAT, draw["push_constants"])[-3]
    assert corner_count == 0, "the vertex stage draws no corner past the scene's"
    assert len(render.writes) == 1


def test_the_depth_picture_is_drawn_into_its_own_target_and_handed_on_in_a_storage_texture(tmp_path: Path):
    each_frame, ctx, states, _, depth = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)

    _, depth_kernel, _ = ctx.gpu_full_access.kernels
    (draw,) = depth_kernel.draws
    (drawn,) = draw["color_targets"]
    assert drawn.format == "r32_float" and "render_attachment" in drawn.usage
    ((copied_from, handed_on),) = ctx.gpu_limited_access.copies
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
    original = tatolab.scene.scene_render._OpenedStage.__init__

    def counting(self: Any, state: SceneState) -> None:
        opened.append(state)
        original(self, state)

    monkeypatch.setattr(tatolab.scene.scene_render._OpenedStage, "__init__", counting)
    each_frame, ctx, states, render, _ = a_scene_render()
    room = str(the_room(tmp_path))
    states.waiting.append(SceneState(room))
    each_frame(ctx)
    states.waiting.append(SceneState(room, THE_FLOOR_RAISED))
    each_frame(ctx)

    (records,) = uploaded(ctx, "rgba32_float", 4096)
    # The records texture's fourth texel is the floor's translation row.
    assert records.pixels[0, 3].tolist() == [0.0, 2.0, 0.0, 1.0]
    assert len(opened) == 1, "the override layer is replaced on the open stage"
    assert len(render.writes) == 2
    colour_kernel, _, _ = ctx.gpu_full_access.kernels
    eyes = [
        struct.unpack(SCENE_RENDER_PUSH_CONSTANT_FORMAT, draw["push_constants"])[16:19]
        for draw in colour_kernel.draws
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


def test_a_moved_prim_writes_the_records_texture_alone(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    room = str(the_room(tmp_path))
    states.waiting.append(SceneState(room))
    each_frame(ctx)
    states.waiting.append(SceneState(room, THE_FLOOR_RAISED))
    each_frame(ctx)

    (vertices,) = geometry(ctx, "vertex")
    (indices,) = geometry(ctx, "index")
    (records,) = uploaded(ctx, "rgba32_float", 4096)
    # The atlas is acquired as the stage opens, before the stand-in a card slot with no video
    # is bound to, which has the atlas's format too.
    atlas, card_video_stand_in = [
        texture for texture in ctx.gpu_limited_access.acquired if texture.format == "rgba8_unorm"
    ]
    assert card_video_stand_in.width == 1
    assert (vertices.writes, indices.writes, records.writes, atlas.writes) == (1, 1, 2, 1)


class DrawingRefused:
    """A stage that opens and follows, but whose drawing raises."""

    def __init__(self, stage: Any) -> None:
        self.stage = stage

    def __getattr__(self, name: str) -> Any:
        return getattr(self.stage, name)

    def drawing_textures(self) -> Any:
        raise ValueError("the drawing is refused")


def test_a_new_scene_that_cannot_be_drawn_leaves_the_last_one_drawn_whole(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    original = tatolab.scene.scene_render._OpenedStage.__init__

    def refusing_the_second_room(self: Any, state: SceneState) -> None:
        original(self, state)
        if state.source.endswith("second.usda"):
            self.stage = DrawingRefused(self.stage)

    monkeypatch.setattr(tatolab.scene.scene_render._OpenedStage, "__init__", refusing_the_second_room)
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
    colour_kernel, _, _ = ctx.gpu_full_access.kernels
    _, raised_draw, refused_draw = colour_kernel.draws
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
    original = tatolab.scene.scene_render._OpenedStage.__init__

    def refusing_the_second_room(self: Any, state: SceneState) -> None:
        original(self, state)
        if state.source.endswith("second.usda"):
            self.stage = DrawingRefused(self.stage)

    monkeypatch.setattr(tatolab.scene.scene_render._OpenedStage, "__init__", refusing_the_second_room)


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
    (held_vertices,) = geometry(ctx, "vertex")
    ctx.gpu_limited_access.refusing = "geometry"
    # More corners than the vertex buffer held: the buffer made for them is refused.
    states.waiting.append(SceneState(room, a_crowd_of_triangles(4)))
    each_frame(ctx)

    assert ctx.not_ready and "refused" in ctx.not_ready[-1]
    assert len(render.writes) == 2, "the node keeps drawing"
    draws = ctx.gpu_full_access.kernels[0].draws
    assert draws[-1]["vertex_buffers"] == [held_vertices] and draws[-1]["index_count"] == 6
    assert held_vertices.floats()[:4] == [-1.0, 0.0, -1.0, 0.0], "it still holds the floor"
    assert draws[-1]["push_constants"] == draws[0]["push_constants"]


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


class StageWithTallerRecords:
    def __init__(self, stage: Any) -> None:
        self.stage = stage

    def __getattr__(self, name: str) -> Any:
        return getattr(self.stage, name)

    def drawing_textures(self) -> Any:
        return TallerRecords(self.stage.drawing_textures())


def test_a_texture_the_gpu_refuses_leaves_the_last_drawing_drawn_from_textures_it_holds(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    each_frame, ctx, states, render, _ = a_scene_render()
    room = str(the_room(tmp_path))
    states.waiting.append(SceneState(room))
    each_frame(ctx)
    (held_records,) = uploaded(ctx, "rgba32_float", 4096)
    # Records a row taller than the texture held: the texture replaced is refused.
    original = tatolab.scene.scene_render._OpenedStage.follow

    def following_with_taller_records(self: Any, state: SceneState) -> None:
        original(self, state)
        if not isinstance(self.stage, StageWithTallerRecords):
            self.stage = StageWithTallerRecords(self.stage)

    monkeypatch.setattr(tatolab.scene.scene_render._OpenedStage, "follow", following_with_taller_records)
    ctx.gpu_limited_access.refusing = "rgba32_float"
    states.waiting.append(SceneState(room, THE_FLOOR_RAISED))
    each_frame(ctx)

    assert ctx.not_ready and "refused" in ctx.not_ready[-1]
    assert len(render.writes) == 2, "the node keeps drawing"
    draws = ctx.gpu_full_access.kernels[0].draws
    assert all(not texture.closed for texture in draws[-1]["bindings"].values())
    assert draws[-1]["bindings"]["records"] is not held_records, "the closed texture is not handed out again"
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

    def drive(self, prim: str, attribute: str, value: float) -> None:
        self.calls.append(("drive", prim, attribute))
        self.stage.drive(prim, attribute, value)

    def stop_driving(self, prim: str, attribute: str) -> None:
        self.calls.append(("stop_driving", prim, attribute))
        self.stage.stop_driving(prim, attribute)


def test_a_new_override_layer_lets_go_of_each_driven_value_and_drives_it_again(tmp_path: Path):
    room = str(the_room(tmp_path))
    driven = (("/World/Floor", "glow", 0.5),)
    opened = tatolab.scene.scene_render._OpenedStage(SceneState(room, "", driven))
    opened.follow(SceneState(room, "", driven))
    recording = RecordingStage(opened.stage)
    opened.stage = recording

    opened.follow(SceneState(room, THE_FLOOR_RAISED, driven))

    assert recording.calls == [
        ("replace_overrides",),
        ("stop_driving", "/World/Floor", "glow"),
        ("drive", "/World/Floor", "glow"),
    ]
    assert opened.state == SceneState(room, THE_FLOOR_RAISED, driven)


def a_camera_at(eye: "tuple[float, float, float]", target: "tuple[float, float, float]") -> Transform:
    """The world transform of a camera at `eye` facing `target` with +Y up, as Studio's orbit
    sets `view_camera`: a Transform multiplying a column, row by row."""
    eye_at, target_at = numpy.array(eye, float), numpy.array(target, float)
    back = (eye_at - target_at) / numpy.linalg.norm(eye_at - target_at)
    right = numpy.cross([0.0, 1.0, 0.0], back)
    right /= numpy.linalg.norm(right)
    up = numpy.cross(back, right)
    world = numpy.identity(4)
    world[:3, 0], world[:3, 1], world[:3, 2], world[:3, 3] = right, up, back, eye_at
    return Transform(tuple(world.flatten().tolist()))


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

    assert {"view_camera", "view_field_of_view", "view_width", "view_height", "pick_at", "view_prim", "editor_view"} <= set(declared)
    assert declared["view_camera"]["may_be_unset"] is True
    assert declared["pick_at"]["may_be_unset"] is True
    assert declared["view_prim"]["may_be_unset"] is True


def test_without_a_view_camera_no_editor_view_is_drawn_or_reported(tmp_path: Path):
    editor = EditorViewInputs()
    each_frame, ctx, states, render, _ = a_scene_render(editor=editor)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    each_frame(ctx)

    colour_kernel, _, _ = ctx.gpu_full_access.kernels
    assert len(colour_kernel.draws) == 2 and len(render.writes) == 2
    assert editor.editor_view.writes == []
    assert ctx.contents_reports == [], "nothing was reported, so there is nothing to take away"


def test_a_view_camera_draws_the_editor_view_from_it_and_leaves_render_as_it_was(tmp_path: Path):
    editor = EditorViewInputs()
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    editor.camera.value = a_camera_at((0.0, 3.0, 3.0), (0.0, 0.0, 0.0))
    each_frame(ctx)

    colour_kernel, depth_kernel, _ = ctx.gpu_full_access.kernels
    without, with_render, with_editor = colour_kernel.draws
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

    colour_kernel, _, _ = ctx.gpu_full_access.kernels
    unpacked = struct.unpack(SCENE_RENDER_PUSH_CONSTANT_FORMAT, colour_kernel.draws[-1]["push_constants"])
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

    *_, pick_kernel = ctx.gpu_full_access.kernels
    assert pick_kernel.arguments["color_attachment_formats"] == ["r32_float"]
    assert "discard_what_is_not_drawn(fragment)" in pick_kernel.arguments["fragment_source"], (
        "the pick pass drops what the colour pass drops"
    )
    pick_kernel.painting = 1.0  # the floor, mesh 0, drawn over the whole view
    editor.pick_at.value = Vector3(*pivot_pixel, 1)
    each_frame(ctx)
    (draw,) = pick_kernel.draws
    colour_kernel, _, _ = ctx.gpu_full_access.kernels
    assert draw["push_constants"] == colour_kernel.draws[-1]["push_constants"], "drawn as the editor view is"
    assert draw["extent"] == (48, 36)
    picked = ctx.contents_reports[-1][0]["properties"]["picked"]
    assert picked == {
        "request": 1.0,
        "path": "/World/Floor",
        "pivot": [0.0, 0.0, 0.0],
        "axes": [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    }

    pick_kernel.painting = 0.0  # nothing drawn there
    editor.pick_at.value = Vector3(1.0, 1.0, 2)
    each_frame(ctx)
    picked = ctx.contents_reports[-1][0]["properties"]["picked"]
    assert picked == {"request": 2.0, "path": None, "pivot": None, "axes": None}


def test_a_picked_prim_moved_by_its_scene_reports_its_new_pivot(tmp_path: Path):
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 3.0, 3.0), (0.0, 0.0, 0.0))
    editor.pick_at.value = Vector3(24.0, 18.0, 7)
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    ctx.gpu_full_access.kernels[2].painting = 1.0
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
    assert ctx.not_ready == [], "the stream's own pictures are still drawn"
    assert warned == ["Scene Render cannot draw its editor view at 50x36: the GPU refused a depth32_float texture"]
    each_frame(ctx)
    assert len(editor.editor_view.writes) == 2, "the next frame tries again"


def test_a_pick_reads_the_mesh_drawn_at_its_pixel_and_draws_once_for_each_new_pick(tmp_path: Path):
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 3.0, 3.0), (0.0, 0.0, 0.0))
    editor.pick_at.value = Vector3(40.9, 30.2, 3)
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    *_, pick_kernel = ctx.gpu_full_access.kernels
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


A_ROOM_WITH_TWO_CAMERA_CARDS_USDA = """#usda 1.0
(
    upAxis = "Y"
)

def Xform "World"
{
    def Mesh "Floor"
    {
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
        point3f[] points = [(-1, 0, -1), (1, 0, -1), (1, 0, 1), (-1, 0, 1)]
    }

    def CameraCard "Presenter"
    {
    }

    def CameraCard "Guest"
    {
    }
}
"""


class Frame:
    def __init__(self, surface_id: str, width: int = 8, height: int = 4) -> None:
        self.surface_id, self.width, self.height = surface_id, width, height


class FramesArriving:
    """A card element's image pin: each read hands on the newest frame, once."""

    def __init__(self, *frames: Frame) -> None:
        self.waiting = list(frames)

    def read(self) -> "Frame | None":
        return self.waiting.pop(0) if self.waiting else None


class CardElement:
    def __init__(self, prim: str, video: "Frame | None" = None, mask: "Frame | None" = None) -> None:
        self.prim = prim
        self.video = FramesArriving(*([video] if video else []))
        self.mask = FramesArriving(*([mask] if mask else []))
        self.depth = FramesArriving()

    def with_prim(self, prim: str) -> "CardElement":
        """This element, its pins as they are, naming `prim` instead."""
        renamed = CardElement(prim)
        renamed.video, renamed.mask, renamed.depth = self.video, self.mask, self.depth
        return renamed


def the_room_with_cards(tmp_path: Path) -> Path:
    room = tmp_path / "cards.usda"
    room.write_text(A_ROOM_WITH_TWO_CAMERA_CARDS_USDA)
    return room


def card_slots_drawn(draw: "dict[str, Any]") -> "tuple[int, int]":
    unpacked = struct.unpack(SCENE_RENDER_PUSH_CONSTANT_FORMAT, draw["push_constants"])
    return unpacked[-2], unpacked[-1]


def test_each_camera_card_maps_to_the_slot_it_draws_from_plus_one_a_byte_each():
    assert pack_card_slots({}) == (0, 0)
    assert pack_card_slots({1: 0, 3: 2, 8: 3}) == (1 | 3 << 16, 4 << 24)
    assert pack_card_slots({0: 0, 9: 1, 2: CARD_IMAGE_SLOTS}) == (0, 0), "out of range is not drawn"


def test_a_card_element_with_a_video_binds_its_frames_and_maps_the_card_it_names(tmp_path: Path):
    cards = ValueInput(
        [
            CardElement("/World/Guest", video=Frame("guest-video"), mask=Frame("guest-mask")),
            CardElement("/World/Presenter"),
        ]
    )
    each_frame, ctx, states, _, _ = a_scene_render(cards=cards)
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    each_frame(ctx)

    colour_kernel, depth_kernel, _ = ctx.gpu_full_access.kernels
    (draw,) = colour_kernel.draws
    copied = dict(ctx.gpu_limited_access.copies)
    assert draw["bindings"]["card_video_0"] is copied["guest-video"]
    assert draw["bindings"]["card_mask_0"] is copied["guest-mask"]
    assert draw["bindings"]["card_video_1"].width == 1, "a slot with no video binds the stand-in"
    assert card_slots_drawn(draw) == (1 << 8, 0), "the Guest, card 2, draws from slot 0; the Presenter not at all"
    assert card_slots_drawn(depth_kernel.draws[0]) == card_slots_drawn(draw)

    each_frame(ctx)
    assert card_slots_drawn(colour_kernel.draws[-1]) == (1 << 8, 0), "the last video stays bound"
    assert colour_kernel.draws[-1]["bindings"]["card_video_0"] is copied["guest-video"]


def test_an_element_naming_no_camera_card_is_warned_of_once_and_draws_nothing(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    warnings: "list[str]" = []
    monkeypatch.setattr(tatolab.scene.scene_render.log, "warning", warnings.append)
    cards = ValueInput([CardElement("/World/Floor", video=Frame("floor-video"))])
    each_frame, ctx, states, _, _ = a_scene_render(cards=cards)
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    each_frame(ctx)
    each_frame(ctx)

    (draw, _) = ctx.gpu_full_access.kernels[0].draws
    assert card_slots_drawn(draw) == (0, 0)
    assert warnings == ["Scene Render's `cards` names '/World/Floor', which is no camera card of its scene"]


def test_an_element_past_the_image_slots_is_warned_of_and_not_drawn(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    warnings: "list[str]" = []
    monkeypatch.setattr(tatolab.scene.scene_render.log, "warning", warnings.append)
    elements = [CardElement("/World/Guest") for _ in range(CARD_IMAGE_SLOTS)]
    elements.append(CardElement("/World/Presenter", video=Frame("late-video")))
    each_frame, ctx, states, _, _ = a_scene_render(cards=ValueInput(elements))
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    each_frame(ctx)

    (draw,) = ctx.gpu_full_access.kernels[0].draws
    assert card_slots_drawn(draw) == (0, 0)
    assert warnings == [f"Scene Render draws the first {CARD_IMAGE_SLOTS} elements of `cards`, not '/World/Presenter'"]


def test_the_colour_pass_blends_a_shadow_over_what_it_falls_on_and_the_others_do_not_blend():
    _, ctx, _, _, _ = a_scene_render()
    colour_kernel, depth_kernel, pick_kernel = ctx.gpu_full_access.kernels

    assert colour_kernel.arguments["color_blend"] == {
        "src_color_factor": "src_alpha",
        "dst_color_factor": "one_minus_src_alpha",
        "src_alpha_factor": "one",
        "dst_alpha_factor": "one_minus_src_alpha",
    }
    assert "color_blend" not in depth_kernel.arguments and "color_blend" not in pick_kernel.arguments


def test_the_scene_render_declares_cards_as_a_pin_group_of_video_mask_and_depth_and_the_prim():
    (cards,) = SceneRender.pin_groups

    assert cards.name == "cards"
    declared: "dict[str, Any]" = {member.port: member for member in cards.members}
    assert list(declared) == ["video", "mask", "depth", "prim"]
    formats = {
        port: declared[port].pin_declaration["pin_type"]["pin_type"]["pixel_formats"]
        for port in ("video", "mask", "depth")
    }
    assert formats == {"video": ["rgba8_unorm"], "mask": ["r8_unorm"], "depth": ["r32_float"]}
    assert declared["prim"].form == "field" and declared["prim"].default == ""


def test_a_slot_with_no_frames_binds_an_empty_video_a_mask_that_shows_all_and_a_depth_all_far(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    each_frame(ctx)

    bound = ctx.gpu_full_access.kernels[0].draws[0]["bindings"]
    video, mask, depth = (bound[name] for name in card_binding_names(0))
    assert (video.writes, mask.writes, depth.writes) == (1, 1, 1)
    assert not video.pixels.any() and (mask.pixels == 255).all() and not depth.pixels.any()


def test_a_frame_the_gpu_refuses_to_copy_in_is_skipped_with_a_warning_and_the_frame_before_stays(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    warnings: "list[str]" = []
    monkeypatch.setattr(tatolab.scene.scene_render.log, "warning", warnings.append)
    element = CardElement("/World/Guest", video=Frame("first-video"))
    each_frame, ctx, states, _, _ = a_scene_render(cards=ValueInput([element]))
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    each_frame(ctx)
    first = dict(ctx.gpu_limited_access.copies)["first-video"]

    element.video.waiting.append(Frame("second-video"))
    ctx.gpu_limited_access.refusing = "copy"
    each_frame(ctx)

    draw = ctx.gpu_full_access.kernels[0].draws[-1]
    assert draw["bindings"]["card_video_0"] is first
    assert card_slots_drawn(draw) == (1 << 8, 0)
    assert warnings == ["Scene Render skips a frame of '/World/Guest''s video: the GPU refused a copy"]


def test_a_slot_whose_element_names_another_card_shows_none_of_the_frames_landed_before(tmp_path: Path):
    element = CardElement("/World/Guest", video=Frame("guest-video"))
    cards = ValueInput([element])
    each_frame, ctx, states, _, _ = a_scene_render(cards=cards)
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    each_frame(ctx)

    cards.value = [element.with_prim("/World/Presenter")]
    each_frame(ctx)

    draw = ctx.gpu_full_access.kernels[0].draws[-1]
    assert card_slots_drawn(draw) == (0, 0), "the Presenter waits for a video of its own"
    assert draw["bindings"]["card_video_0"].width == 1


def test_an_element_naming_no_card_yet_draws_nothing_and_is_not_warned_of(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    warnings: "list[str]" = []
    monkeypatch.setattr(tatolab.scene.scene_render.log, "warning", warnings.append)
    each_frame, ctx, states, _, _ = a_scene_render(cards=ValueInput([CardElement("", video=Frame("video"))]))
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    each_frame(ctx)

    (draw,) = ctx.gpu_full_access.kernels[0].draws
    assert card_slots_drawn(draw) == (0, 0)
    assert warnings == []
