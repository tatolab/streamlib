# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render draws the shadows of its most powerful lights into tiles of one atlas, once for
each drawing it takes up, and lights each surface by how much of each light reaches it."""

from __future__ import annotations

import math
from pathlib import Path
from typing import Any

import numpy
import pytest
from scene_render_stand_ins import THE_FLOOR_RAISED, a_scene_render
from tatolab.scene import SceneState, scene_render_shadows
from tatolab.scene.scene_render_shadow_shaders import SCENE_RENDER_SHADOW_VERTEX_SLANG
from tatolab.scene.scene_render_shadows import (
    DISTANT,
    FIRST_TILE_AFTER_THE_LIGHTS,
    MOST_SHADOW_TILES,
    SHADOW_READ_SLANG,
    RECT,
    SHADOW_ATLAS_BINDING,
    SHADOW_ATLAS_FORMAT,
    SHADOW_ATLAS_SIZE,
    SHADOW_VIEWS_BINDING,
    SPHERE,
    TEXELS_PER_SHADOW_TILE,
    ShadowedLight,
    orthographic_tile,
    perspective_tile,
    shadowed,
    tiles_of,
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
    spot = a_light(3, SPHERE, 0.05, cone_cosine=math.cos(math.radians(35.0)))
    panel = a_light(4, RECT, 0.1, size=0.5)

    chosen = shadowed([*bulbs, spot, panel])

    assert [light.index for light in chosen] == [1, 2, 4, 3]
    assert sum(light.tiles for light in chosen) == 6 + 6 + 1 + 1


def test_every_light_casts_a_shadow_while_the_atlas_has_a_tile_for_it():
    spots = [a_light(index, SPHERE, 1.0 + index, cone_cosine=0.8) for index in range(MOST_SHADOW_TILES + 4)]

    chosen = shadowed(spots)

    assert len(chosen) == MOST_SHADOW_TILES, "a light behind a desk lights the floor through it unshadowed"
    assert [light.index for light in chosen] == list(range(MOST_SHADOW_TILES + 3, 3, -1))


def test_a_distant_light_outshines_every_other():
    sun = a_light(0, DISTANT, 0.001)
    bulb = a_light(1, SPHERE, 1000.0, size=1.0)

    assert [light.index for light in shadowed([bulb, sun])] == [0, 1]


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
    centre = numpy.array([1.0, 0.0, 0.0])
    tile = orthographic_tile(numpy.array([0.0, -1.0, 0.0]), (centre, 2.0))

    assert numpy.allclose(projected(tile, (1.0, 0.0, 0.0)), [0.0, 0.0, 0.5])
    assert numpy.allclose(projected(tile, (1.0, 2.0, 0.0))[2], 0.0)
    assert numpy.allclose(projected(tile, (1.0, -2.0, 0.0))[2], 1.0)
    assert numpy.allclose(numpy.abs(projected(tile, (3.0, 0.0, 0.0))[:2]), [1.0, 0.0])


def test_a_bulb_sees_all_around_it_through_six_views_and_a_spot_through_one_its_cone_wide():
    bounds = (numpy.zeros(3), 1.0)
    bulb_tiles = tiles_of(a_light(0, SPHERE, 1.0), bounds)
    spot_tiles = tiles_of(a_light(1, SPHERE, 1.0, cone_cosine=math.cos(math.radians(30.0))), bounds)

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
    colour_kernel = ctx.gpu_full_access.kernels[0]

    (draw,) = shadow_kernel.draws
    assert shadow_kernel.arguments["color_attachment_formats"] == ["r32_float"]
    assert draw["instance_count"] == 6, "the bulb's six views"
    assert draw["extent"] == (SHADOW_ATLAS_SIZE, SHADOW_ATLAS_SIZE)
    (atlas,) = draw["color_targets"]
    assert set(draw["bindings"]) - set(colour_kernel.draws[0]["bindings"]) == set()
    assert all(drawn["bindings"][SHADOW_ATLAS_BINDING] is atlas for drawn in colour_kernel.draws)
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
    bound = ctx.gpu_full_access.kernels[0].draws[0]["bindings"]
    assert bound[SHADOW_ATLAS_BINDING].width == 1, "a stand-in no light reads"
    assert SHADOW_VIEWS_BINDING in bound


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
    views = ctx.gpu_full_access.kernels[0].draws[-1]["bindings"][SHADOW_VIEWS_BINDING]
    assert views.pixels.reshape(-1, 4)[0, 0] == -1.0, "the bulb casts no shadow"


def test_a_perspective_tile_keeps_bounds_off_its_axis_past_its_near_depth():
    # A bulb's -Z face, with the bounds off to one side: their nearest point along the view is
    # nearer than their distance from the light.
    bounds = (numpy.array([3.0, 0.0, -4.0]), 0.15)
    tile = perspective_tile(numpy.zeros(3), numpy.array([0.0, 0.0, -1.0]), 90.0, bounds)

    nearest = projected(tile, (3.0, 0.0, -3.9))
    farthest = projected(tile, (3.0, 0.0, -4.1))
    assert 0.0 <= nearest[2] < farthest[2] <= 1.0


def test_a_spot_whose_cone_closes_to_nothing_still_has_a_view():
    (tile,) = tiles_of(a_light(0, SPHERE, 1.0, cone_cosine=1.0), (numpy.zeros(3), 1.0))

    assert numpy.all(numpy.isfinite(numpy.array(tile)))


def test_the_shadow_pass_and_the_color_pass_read_each_tiles_view_where_the_views_lay_it(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(the_lit_room(tmp_path)))
    each_frame(ctx)

    views = ctx.gpu_full_access.kernels[0].draws[-1]["bindings"][SHADOW_VIEWS_BINDING].pixels.reshape(-1, 4)
    light_count = 2
    first_tile = light_count + FIRST_TILE_AFTER_THE_LIGHTS
    assert not views[light_count:first_tile].any(), "the room's dome has no image, so no suns"
    assert views[first_tile + 5, 1] == 1.0, "the bulb's first view, a perspective one"
    assert views[first_tile + TEXELS_PER_SHADOW_TILE * 6 :].sum() == 0.0, "its six views and no more"
    read_from = f"view.light_count + {FIRST_TILE_AFTER_THE_LIGHTS}u + tile *"
    assert read_from in SCENE_RENDER_SHADOW_VERTEX_SLANG
    assert read_from in SHADOW_READ_SLANG
