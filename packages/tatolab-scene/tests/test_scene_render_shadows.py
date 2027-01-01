# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render draws the shadows of its most powerful lights into tiles of one atlas, once for
each drawing it takes up, and lights each surface by how much of each light reaches it."""

from __future__ import annotations

import dataclasses
import math
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import numpy
import pytest
from scene_render_frame_program_stand_in import FrameDroppedStandIn
from scene_render_stand_ins import THE_FLOOR_RAISED, GpuStandIn, ValueInput, a_scene_render, matte_kernel
from tatolab.scene import SceneState, _native, scene_render_shadows
from tatolab.scene.scene_render_dome_suns import DomeSun
from tatolab.scene.scene_render_shadow_shaders import SCENE_RENDER_SHADOW_VERTEX_SLANG
from tatolab.scene.scene_render_shadow_tiles import TilesInTurns
from tatolab.scene.scene_render_lights_casting_shadows import (
    DISTANT,
    FAINTEST_SHADOWED_SHARE,
    MOST_SHADOW_TILES,
    RECT,
    SPHERE,
    ShadowedLight,
    lights_of,
    casting_shadows,
    meshes_measured_at,
)
from tatolab.scene.scene_render_shadows import (
    FIRST_TILE_AFTER_THE_LIGHTS,
    FOCAL_OF_A_CUBE_FACE,
    SHADOW_READ_SLANG,
    SHADOW_ATLAS_BINDING,
    SHADOW_ATLAS_FORMAT,
    SHADOW_ATLAS_SIZE,
    SHADOW_VIEWS_BINDING,
    TEXELS_PER_SHADOW_TILE,
    VIEWS_OF_A_HALF,
    Shadows,
    ShadowViews,
    orthographic_tile,
    perspective_tile,
    tiles_of,
    views_of_each,
)

A_LIT_ROOM_USDA = """#usda 1.0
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

    def SphereLight "Bulb"
    {
        float inputs:intensity = 10
        float inputs:radius = 0.1
        double3 xformOp:translate = (0, 2, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }

    def DomeLight "Sky"
    {
        float inputs:intensity = 0.3
    }
}
"""

NO_CONE = -2.0
#: One mesh every light of these tests lies within reach of: its middle and how far it reaches.
ONE_MESH = numpy.array([[0.0, 0.0, 0.0, 1.0]])


def a_light(index: int, kind: int, intensity: float, size: float = 0.1, cone_cosine: float = NO_CONE) -> ShadowedLight:
    return ShadowedLight(index, kind, intensity, cone_cosine, size, numpy.zeros(3), numpy.array([0.0, -1.0, 0.0]))


def projected(tile: "list[list[float]]", point: "tuple[float, float, float]") -> "numpy.ndarray":
    """`point` in a tile's clip space, divided by its w."""
    clip = numpy.array(tile[:4]) @ numpy.array([*point, 1.0])
    return clip[:3] / clip[3]


def the_lit_room(tmp_path: Path) -> str:
    room = tmp_path / "lit_room.usda"
    room.write_text(A_LIT_ROOM_USDA)
    return str(room)


def test_the_most_powerful_lights_cast_a_shadow_while_their_tiles_fit_in_the_atlas():
    # Three bulbs take six tiles each: the third does not fit beside the first two.
    bulbs = [a_light(index, SPHERE, intensity) for index, intensity in enumerate((1.0, 30.0, 20.0))]
    spot = a_light(3, SPHERE, 2.0, cone_cosine=math.cos(math.radians(35.0)))
    panel = a_light(4, RECT, 4.0, size=0.5)

    chosen = casting_shadows([*bulbs, spot, panel], ONE_MESH)[0]

    assert [light.index for light in chosen] == [1, 2, 4, 3]
    assert sum(light.tiles for light in chosen) == 6 + 6 + 1 + 1


def test_every_light_casts_a_shadow_while_the_atlas_has_a_tile_for_it():
    spots = [a_light(index, SPHERE, 1.0 + index, cone_cosine=0.8) for index in range(MOST_SHADOW_TILES + 4)]

    chosen = casting_shadows(spots, ONE_MESH)[0]

    assert len(chosen) == MOST_SHADOW_TILES, "a light behind a desk lights the floor through it unshadowed"
    assert [light.index for light in chosen] == list(range(MOST_SHADOW_TILES + 3, 3, -1))


def test_a_light_too_faint_beside_the_brightest_casts_no_shadow():
    bright = a_light(0, SPHERE, 100.0, cone_cosine=0.8)
    faint = a_light(1, SPHERE, 100.0 * FAINTEST_SHADOWED_SHARE * 0.9, cone_cosine=0.8)
    far = ShadowedLight(2, SPHERE, 100.0, 0.8, 0.1, numpy.array([0.0, 0.0, 10.0]), numpy.array([0.0, -1.0, 0.0]))

    chosen, _ = casting_shadows([bright, faint, far], ONE_MESH)

    assert [light.index for light in chosen] == [0], "nor does one as bright but far from the scene"


@pytest.mark.parametrize(("kind", "casts"), [(SPHERE, True), (RECT, False)])
def test_a_lamp_faint_in_the_scene_casts_a_shadow_over_what_it_lights_nearby(kind: int, casts: bool):
    street = numpy.array([[float(x), 0.0, 0.0, 1.0] for x in range(100)])
    sky_lamp = ShadowedLight(0, SPHERE, 10_000.0, 0.8, 0.1, numpy.array([50.0, 40.0, 0.0]), numpy.array([0.0, -1.0, 0.0]))
    headlight = ShadowedLight(1, kind, 5.0, 0.8, 0.5, numpy.array([0.0, 0.7, 0.0]), numpy.array([1.0, 0.0, 0.0]))

    chosen, _ = casting_shadows([sky_lamp, headlight], street)

    assert [light.index for light in chosen] == ([0, 1] if casts else [0])


def test_a_lamp_counts_for_the_room_around_it_however_wide_the_sky_is():
    room = [[x, 0.0, z, 0.5] for x in range(-3, 4) for z in range(-3, 4)]
    sky = [[0.0, 0.0, 0.0, 6000.0]]
    lamp = ShadowedLight(0, SPHERE, 100.0, 0.8, 0.1, numpy.array([0.0, 3.0, 0.0]), numpy.array([0.0, -1.0, 0.0]))
    sun = DomeSun(numpy.array([0.0, 1.0, 0.0]), 0.1, numpy.full(3, 5.0))

    lamps, suns = casting_shadows([lamp], numpy.array(room + sky), [sun], (1.0, 1.0, 1.0))

    assert (lamps, suns) == ([lamp], [0])


def test_a_drawing_measures_its_lights_at_the_meshes_its_bounds_take_in(tmp_path: Path):
    textures = _native.SceneStage(the_lit_room(tmp_path), "", str(tmp_path / "scratch")).drawing_textures()

    assert meshes_measured_at(textures).tolist() == [[0.0, 0.0, 0.0, pytest.approx(math.sqrt(2.0))]]


@pytest.mark.parametrize("facing", [(0.0, -1.0, 0.0), (0.0, 0.0, 2.0), (0.6, -0.5, 0.4), (-0.2, 0.9, 0.7)])
def test_a_panel_sees_the_whole_half_it_shines_into_while_the_atlas_has_the_tiles(facing: "tuple[float, ...]"):
    panel = dataclasses.replace(a_light(0, RECT, 1.0), facing=numpy.array(facing))
    tiles = tiles_of(panel, (numpy.zeros(3), 1.0), VIEWS_OF_A_HALF)

    for point in numpy.random.default_rng(7).normal(size=(400, 3)):
        point = point * (1.0 if point @ panel.facing > 0.0 else -1.0)
        # The view the color pass picks, by the first view's rows.
        x, y, _, ahead = numpy.array(tiles[0][:4]) @ numpy.array([*point, 1.0])
        if ahead * FOCAL_OF_A_CUBE_FACE >= max(abs(x), abs(y)):
            view = 0
        elif abs(x) >= abs(y):
            view = 1 if x > 0.0 else 2
        else:
            view = 3 if y > 0.0 else 4
        assert numpy.abs(projected(tiles[view], point)[:2]).max() <= FOCAL_OF_A_CUBE_FACE + 1e-9, "inside its face"

    bulb = a_light(1, SPHERE, 1.0)
    assert views_of_each([bulb, panel, panel], 4) == [6, VIEWS_OF_A_HALF, 1]
    assert len(tiles_of(panel, (numpy.zeros(3), 1.0), 1)) == 1


def test_a_distant_light_outshines_every_other():
    sun = a_light(0, DISTANT, 0.001)
    bulb = a_light(1, SPHERE, 1000.0, size=1.0)

    assert [light.index for light in casting_shadows([bulb, sun], ONE_MESH)[0]] == [0, 1]


def test_a_distant_light_s_shadow_is_as_soft_as_the_angle_it_is_seen_across():
    a_quarter_turn = a_light(0, DISTANT, 1.0, size=math.tan(math.radians(45.0)))

    assert a_quarter_turn.softness == pytest.approx(1.0)


def test_a_perspective_tile_takes_its_bounds_between_its_near_and_far_depths():
    bounds = (numpy.array([0.0, 0.0, 0.0]), 1.0)
    tile = perspective_tile(numpy.array([0.0, 3.0, 0.0]), numpy.array([0.0, -1.0, 0.0]), 90.0, bounds)

    assert numpy.allclose(projected(tile, (0.0, 0.0, 0.0))[:2], 0.0), "straight ahead is the tile's middle"
    assert math.isclose(projected(tile, (0.0, 1.0, 0.0))[2], 0.0, abs_tol=1e-9), "the bounds' nearest point"
    assert math.isclose(projected(tile, (0.0, -1.0, 0.0))[2], 1.0, abs_tol=1e-9), "the bounds' farthest point"
    # 45 degrees off the middle is the edge of a view 90 degrees wide.
    assert math.isclose(abs(projected(tile, (1.0, 2.0, 0.0))[0]), 1.0, abs_tol=1e-9)
    assert math.isclose(numpy.dot(tile[4], [0.0, 0.0, 0.0, 1.0]), 3.0), "its depth row measures along the view"


def test_an_orthographic_tile_fits_the_whole_scene_in_view():
    center = numpy.array([1.0, 0.0, 0.0])
    tile = orthographic_tile(numpy.array([0.0, -1.0, 0.0]), (center, 2.0))

    assert numpy.allclose(projected(tile, (1.0, 0.0, 0.0)), [0.0, 0.0, 0.5])
    assert numpy.allclose(projected(tile, (1.0, 2.0, 0.0))[2], 0.0)
    assert numpy.allclose(projected(tile, (1.0, -2.0, 0.0))[2], 1.0)
    assert numpy.allclose(numpy.abs(projected(tile, (3.0, 0.0, 0.0))[:2]), [1.0, 0.0])


def test_a_bulb_sees_all_around_it_through_six_views_and_a_spot_through_one_its_cone_wide():
    bounds = (numpy.zeros(3), 1.0)
    bulb_tiles = tiles_of(a_light(0, SPHERE, 1.0), bounds, 6)
    spot_tiles = tiles_of(a_light(1, SPHERE, 1.0, cone_cosine=math.cos(math.radians(30.0))), bounds, 1)

    assert len(bulb_tiles) == 6 and len(spot_tiles) == 1
    for tile in bulb_tiles:
        assert len(tile) == TEXELS_PER_SHADOW_TILE
    # A point along each axis lands in the middle of the view along it.
    for tile, axis in zip(bulb_tiles, [sign * axis for axis in numpy.eye(3) for sign in (1.0, -1.0)]):
        assert numpy.allclose(projected(tile, tuple(axis * 0.5))[:2], 0.0)
    # The spot's view is wider than its cone, 60 degrees across.
    edge = projected(spot_tiles[0], (math.tan(math.radians(30.0)), -1.0, 0.0))
    assert 0.8 < abs(edge[0]) < 1.0


def test_the_shadows_are_drawn_once_for_each_drawing_taken_up_ahead_of_its_other_passes(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    room = the_lit_room(tmp_path)
    states.waiting.append(SceneState(room))
    each_frame(ctx)
    each_frame(ctx)
    shadow_kernel = ctx.gpu_full_access.kernels[4]
    surfaces = matte_kernel(ctx)

    (draw,) = shadow_kernel.draws
    assert shadow_kernel.arguments["color_attachment_formats"] == ["r32_float"]
    assert draw["instance_count"] == 6, "the bulb's six views"
    assert draw["extent"] == (SHADOW_ATLAS_SIZE, SHADOW_ATLAS_SIZE)
    (atlas,) = draw["color_targets"]
    assert set(draw["bindings"]) - set(surfaces.draws[0]["bindings"]) == set()
    assert all(drawn["bindings"][SHADOW_ATLAS_BINDING] is atlas for drawn in surfaces.draws)
    first_batch = ctx.gpu_limited_access.batches[0]
    assert first_batch[0] is shadow_kernel, "drawn before the passes that read it"
    assert shadow_kernel not in ctx.gpu_limited_access.batches[1], "the next frame keeps the atlas"

    states.waiting.append(SceneState(room, THE_FLOOR_RAISED))
    each_frame(ctx)

    assert len(shadow_kernel.draws) == 2, "a change taken up draws them again"


def test_the_shadow_pass_binds_only_what_its_shaders_read(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    shadow_kernel = ctx.gpu_full_access.kernels[4]
    # What the engine reflects of the shadow pass's shaders: its fragment stage drops every
    # camera card before reading one's mask, so the compiler leaves the masks out.
    shadow_kernel.binding_names = [
        name for name in shadow_kernel.binding_names if not name.startswith("card_mask_")
    ]
    states.waiting.append(SceneState(the_lit_room(tmp_path)))
    each_frame(ctx)

    (draw,) = shadow_kernel.draws
    assert set(draw["bindings"]) <= set(shadow_kernel.binding_names)
    assert SHADOW_VIEWS_BINDING in draw["bindings"]


def test_a_scene_without_lights_casting_a_shadow_draws_none(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    room = tmp_path / "dome_only.usda"
    room.write_text(A_LIT_ROOM_USDA.replace('def SphereLight "Bulb"', 'def Xform "NoBulb"'))
    states.waiting.append(SceneState(str(room)))
    each_frame(ctx)

    assert ctx.gpu_full_access.kernels[4].draws == []
    bound = matte_kernel(ctx).draws[0]["bindings"]
    assert bound[SHADOW_ATLAS_BINDING].width == 1, "a stand-in no light reads"
    assert SHADOW_VIEWS_BINDING in bound


def test_shadows_turned_off_draw_none_let_go_of_the_atlas_and_come_back(tmp_path: Path):
    shadows = ValueInput(True)
    each_frame, ctx, states, render, _ = a_scene_render(shadows=shadows)
    states.waiting.append(SceneState(the_lit_room(tmp_path)))
    each_frame(ctx)
    shadow_kernel, surfaces = ctx.gpu_full_access.kernels[4], matte_kernel(ctx)
    (atlas,) = shadow_kernel.draws[0]["color_targets"]

    shadows.value = False
    each_frame(ctx)
    each_frame(ctx)

    unshadowed = surfaces.draws[-1]["bindings"]
    assert len(shadow_kernel.draws) == 1, "no shadow is drawn while they are off"
    assert unshadowed[SHADOW_VIEWS_BINDING].pixels.reshape(-1, 4)[0, 0] == -1.0, "the bulb casts none"
    assert unshadowed[SHADOW_ATLAS_BINDING].width == 1
    assert atlas.closed, "the memory they took is let go of"

    shadows.value = True
    each_frame(ctx)

    assert len(shadow_kernel.draws) == 2, "turned back on, they are drawn without a change of the scene"
    assert surfaces.draws[-1]["bindings"][SHADOW_ATLAS_BINDING].width == SHADOW_ATLAS_SIZE
    assert len(render.writes) == 4, "every frame is drawn"


def test_shadows_turned_off_while_the_newest_scene_is_refused_leave_the_one_still_drawn(tmp_path: Path):
    shadows = ValueInput(True)
    each_frame, ctx, states, render, _ = a_scene_render(shadows=shadows)
    states.waiting.append(SceneState(the_lit_room(tmp_path)))
    each_frame(ctx)
    states.waiting.append(SceneState(str(tmp_path / "no_such_room.usda")))
    each_frame(ctx)
    surfaces = matte_kernel(ctx)
    assert surfaces.draws[-1]["bindings"][SHADOW_ATLAS_BINDING].width == SHADOW_ATLAS_SIZE
    not_ready = list(ctx.not_ready)

    shadows.value = False
    each_frame(ctx)

    assert surfaces.draws[-1]["bindings"][SHADOW_ATLAS_BINDING].width == 1
    assert ctx.not_ready[-1] == not_ready[-1], "the refused scene is still what the node reports"
    shadows.value = True
    each_frame(ctx)
    assert surfaces.draws[-1]["bindings"][SHADOW_ATLAS_BINDING].width == SHADOW_ATLAS_SIZE
    assert len(render.writes) == 4


def test_shadows_whose_turning_off_is_refused_keep_the_atlas_the_surfaces_still_read(tmp_path: Path):
    shadows = ValueInput(True)
    each_frame, ctx, states, _, _ = a_scene_render(shadows=shadows)
    states.waiting.append(SceneState(the_lit_room(tmp_path)))
    each_frame(ctx)
    surfaces = matte_kernel(ctx)
    atlas = surfaces.draws[-1]["bindings"][SHADOW_ATLAS_BINDING]

    shadows.value = False
    ctx.gpu_limited_access.refusing = SHADOW_ATLAS_FORMAT  # The one-texel picture bound in its place.
    each_frame(ctx)

    assert surfaces.draws[-1]["bindings"][SHADOW_ATLAS_BINDING] is atlas
    assert not atlas.closed


def the_bulb_as_read(tmp_path: Path, authoring: str) -> ShadowedLight:
    """The bulb of the lit room with `authoring` among its attributes, as its record holds it."""
    room = tmp_path / "authored_room.usda"
    room.write_text(A_LIT_ROOM_USDA.replace("float inputs:radius = 0.1", f"float inputs:radius = 0.1\n{authoring}"))
    stage = _native.SceneStage(str(room), "", str(tmp_path / "scratch"))
    (bulb,) = lights_of(stage.drawing_textures())
    return bulb


def test_a_light_s_own_shadow_attributes_turn_it_off_and_soften_its_edges(tmp_path: Path):
    plain = the_bulb_as_read(tmp_path, "")
    softer = the_bulb_as_read(tmp_path, "float inputs:shadow:softness = 3")
    hard = the_bulb_as_read(tmp_path, "float inputs:shadow:softness = 0")
    turned_off = the_bulb_as_read(tmp_path, "bool inputs:shadow:enable = 0")

    assert plain.softness == pytest.approx(0.1), "as soft as the light is large"
    assert softer.softness == pytest.approx(0.3)
    assert hard.softness == 0.0
    assert [light.casts_shadow for light in (plain, softer, hard, turned_off)] == [True, True, True, False]
    assert casting_shadows([turned_off], ONE_MESH)[0] == []


def test_a_light_s_record_holds_how_much_of_it_surfaces_mirror(tmp_path: Path):
    mirrored = []
    for authored in ("", "float inputs:specular = 0", "float inputs:specular = 0.25", "float inputs:specular = -1"):
        room = tmp_path / "shining_room.usda"
        room.write_text(A_LIT_ROOM_USDA.replace("float inputs:radius = 0.1", f"float inputs:radius = 0.1\n{authored}"))
        textures = _native.SceneStage(str(room), "", str(tmp_path / "scratch")).drawing_textures()
        records = numpy.frombuffer(textures.records, dtype="<f4").reshape(-1, 4)
        mirrored.append(float(records[textures.first_light_texel + 5, 3]))

    assert mirrored == [1.0, 0.0, 0.25, 0.0]


def test_a_light_whose_shadow_is_off_takes_no_tiles_from_the_rest():
    lights = [
        ShadowedLight(index, SPHERE, 10.0, NO_CONE, 0.1, numpy.zeros(3), numpy.zeros(3), casts_shadow=index != 0)
        for index in range(3)
    ]

    assert [light.index for light in casting_shadows(lights, ONE_MESH)[0]] == [1, 2]


def test_a_gpu_refusing_the_atlas_lights_the_scene_without_shadows_warning_once(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    warned: "list[str]" = []
    monkeypatch.setattr(scene_render_shadows.log, "warning", lambda message, **attrs: warned.append(message))
    each_frame, ctx, states, render, _ = a_scene_render()
    room = the_lit_room(tmp_path)
    acquire_texture = ctx.gpu_limited_access.acquire_texture

    def refusing_the_atlas(width: int, height: int, texture_format: str, *rest: Any, **keywords: Any) -> Any:
        if (width, texture_format) == (SHADOW_ATLAS_SIZE, SHADOW_ATLAS_FORMAT):
            raise RuntimeError(f"the GPU refused a {texture_format} texture")
        return acquire_texture(width, height, texture_format, *rest, **keywords)

    monkeypatch.setattr(ctx.gpu_limited_access, "acquire_texture", refusing_the_atlas)
    states.waiting.append(SceneState(room))
    each_frame(ctx)
    states.waiting.append(SceneState(room, THE_FLOOR_RAISED))
    each_frame(ctx)

    assert ctx.gpu_full_access.kernels[4].draws == []
    assert len(render.writes) == 2, "the node keeps drawing"
    assert warned == ["Scene Render lights its scene without shadows: the GPU refused a r32_float texture"]
    views = matte_kernel(ctx).draws[-1]["bindings"][SHADOW_VIEWS_BINDING]
    assert views.pixels.reshape(-1, 4)[0, 0] == -1.0, "the bulb casts no shadow"
    assert views.locks == 0, "the views are filled through pixel buffers the GPU copies in"


def views_of_rows(rows: int) -> ShadowViews:
    """Views `rows` rows tall, of lights casting no shadow."""
    return ShadowViews(numpy.full((rows * _native.DrawingTextures.DATA_TEXTURE_WIDTH, 4), -1.0, numpy.float32), rows, 0)


@pytest.mark.parametrize(
    ("refusing", "failure"),
    [("pixel buffer rgba32_float", RuntimeError), ("fill past the budget", FrameDroppedStandIn)],
)
def test_views_of_a_new_height_whose_fill_fails_leave_the_views_handed_out_last_open(
    monkeypatch: pytest.MonkeyPatch, refusing: str, failure: type
):
    gpu = GpuStandIn()
    drawing = SimpleNamespace(instanced=[])
    shadows = Shadows(kernel=None, suns=SimpleNamespace(in_the_stage=lambda textures: []), in_turns=TilesInTurns(SimpleNamespace(create_graphics_kernel=lambda **arguments: None), {}))
    monkeypatch.setattr(scene_render_shadows, "shadow_views_of", lambda textures, suns, casting=True, widened=1.0: views_of_rows(1))
    handed_out = shadows.take_up(gpu, drawing)[SHADOW_VIEWS_BINDING]
    monkeypatch.setattr(scene_render_shadows, "shadow_views_of", lambda textures, suns, casting=True, widened=1.0: views_of_rows(2))
    gpu.refusing = refusing

    with pytest.raises(failure):
        shadows.take_up(gpu, drawing)

    assert not handed_out.closed, "the surfaces still read the views handed out last"
    taller = [texture for texture in gpu.acquired if texture.format == "rgba32_float" and texture.height == 2]
    assert [texture.closed for texture in taller] == [True], "the views the fill failed on are let go"
    assert shadows.take_up(gpu, drawing)[SHADOW_VIEWS_BINDING].height == 2
    assert handed_out.closed, "views replaced once the new ones are filled are let go"


def test_a_perspective_tile_keeps_bounds_off_its_axis_past_its_near_depth():
    # A bulb's -Z face, with the bounds off to one side: their nearest point along the view is
    # nearer than their distance from the light.
    bounds = (numpy.array([3.0, 0.0, -4.0]), 0.15)
    tile = perspective_tile(numpy.zeros(3), numpy.array([0.0, 0.0, -1.0]), 90.0, bounds)

    nearest = projected(tile, (3.0, 0.0, -3.9))
    farthest = projected(tile, (3.0, 0.0, -4.1))
    assert 0.0 <= nearest[2] < farthest[2] <= 1.0


def test_a_spot_whose_cone_closes_to_nothing_still_has_a_view():
    (tile,) = tiles_of(a_light(0, SPHERE, 1.0, cone_cosine=1.0), (numpy.zeros(3), 1.0), 1)

    assert numpy.all(numpy.isfinite(numpy.array(tile)))


def test_the_shadow_pass_and_the_surfaces_read_each_tiles_view_where_the_views_lay_it(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(the_lit_room(tmp_path)))
    each_frame(ctx)

    views = matte_kernel(ctx).draws[-1]["bindings"][SHADOW_VIEWS_BINDING].pixels.reshape(-1, 4)
    light_count = 2
    first_tile = light_count + FIRST_TILE_AFTER_THE_LIGHTS
    assert not views[light_count:first_tile].any(), "the room's dome has no image, so no suns"
    assert views[first_tile + 5, 1] == 1.0, "the bulb's first view, a perspective one"
    assert views[first_tile + TEXELS_PER_SHADOW_TILE * 6 :].sum() == 0.0, "its six views and no more"
    read_from = f"view.light_count + {FIRST_TILE_AFTER_THE_LIGHTS}u + tile *"
    assert read_from in SCENE_RENDER_SHADOW_VERTEX_SLANG
    assert read_from in SHADOW_READ_SLANG
