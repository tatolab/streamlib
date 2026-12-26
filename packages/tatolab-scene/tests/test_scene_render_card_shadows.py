# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render draws the shadows its camera cards cast into a card shadow atlas every frame,
through the shadow atlas's tiles, drawing only the cards' casters, and lights each surface by
what both atlases leave of each light."""

from __future__ import annotations

from pathlib import Path
from typing import Any

import pytest
from scene_render_stand_ins import ValueInput, a_scene_render, kernel_labeled
from tatolab.scene import SceneState, scene_render_card_shadows
from tatolab.scene.scene_render_shadows import (
    CARD_SHADOW_ATLAS_BINDING,
    CARD_SHADOW_ATLAS_FORMAT,
    CARD_SHADOW_ATLAS_SIZE,
    SHADOW_VIEWS_BINDING,
)

A_LIT_ROOM_WITH_A_PRESENTER_USDA = """#usda 1.0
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
        CAST_SHADOW
    }

    def SphereLight "Bulb"
    {
        float inputs:intensity = 10
        float inputs:radius = 0.1
        double3 xformOp:translate = (0, 2, 1)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }
}
"""

#: The floor's two triangles, laid out before the card.
FLOOR_CORNERS = 6


def the_lit_room_with_a_presenter(tmp_path: Path, cast_shadow: str = "") -> str:
    room = tmp_path / "lit_room_with_a_presenter.usda"
    room.write_text(A_LIT_ROOM_WITH_A_PRESENTER_USDA.replace("CAST_SHADOW", cast_shadow))
    return str(room)


def test_a_card_s_shadow_is_drawn_every_frame_through_each_tile_from_its_caster_alone(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(the_lit_room_with_a_presenter(tmp_path)))
    each_frame(ctx)
    each_frame(ctx)
    card_shadow_kernel = kernel_labeled(ctx, "scene-render-card-shadows")
    color_kernel = ctx.gpu_full_access.kernels[0]

    assert card_shadow_kernel.arguments["color_attachment_formats"] == [CARD_SHADOW_ATLAS_FORMAT]
    assert card_shadow_kernel.arguments["samplers"] == {}, "its shaders read no material atlas"
    assert len(card_shadow_kernel.draws) == 2, "drawn again each frame, as the video changes"
    draw = card_shadow_kernel.draws[-1]
    assert draw["instance_count"] == 6, "the bulb's six views"
    assert draw["extent"] == (CARD_SHADOW_ATLAS_SIZE, CARD_SHADOW_ATLAS_SIZE)
    assert draw["index_count"] > 0
    assert draw["first_index"] == FLOOR_CORNERS, "after the floor, ahead of the card drawn see-through after it"
    assert SHADOW_VIEWS_BINDING in draw["bindings"]
    assert set(draw["bindings"]) <= set(card_shadow_kernel.binding_names)
    (atlas,) = draw["color_targets"]
    assert color_kernel.draws[-1]["bindings"][CARD_SHADOW_ATLAS_BINDING] is atlas


def test_every_flat_texture_the_node_acquires_for_itself_stays_in_the_node(tmp_path: Path):
    each_frame, ctx, states, render, _ = a_scene_render()
    states.waiting.append(SceneState(the_lit_room_with_a_presenter(tmp_path)))
    each_frame(ctx)

    assert len(render.writes) == 1
    # A depth texture, a mip chain and a cube stay in the engine whatever the node asks.
    flat = [
        each
        for each in ctx.gpu_limited_access.acquired
        if each.mip_level_count == 1 and not each.cube and not each.format.startswith("depth")
    ]
    assert CARD_SHADOW_ATLAS_SIZE in {each.width for each in flat}, "the atlases are among them"
    assert [each for each in flat if not each.stays_in_the_node] == [], "the node publishes its output rings alone"


def test_a_card_that_casts_no_shadow_draws_no_card_shadow_atlas(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(the_lit_room_with_a_presenter(tmp_path, "bool castShadow = 0")))
    each_frame(ctx)

    assert kernel_labeled(ctx, "scene-render-card-shadows").draws == []
    bound = ctx.gpu_full_access.kernels[0].draws[0]["bindings"]
    assert bound[CARD_SHADOW_ATLAS_BINDING].width == 1, "a stand-in the color pass reads as none"


def test_a_gpu_refusing_the_card_shadow_atlas_draws_the_cards_without_shadows_warning_once(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    warned: "list[str]" = []
    monkeypatch.setattr(scene_render_card_shadows.log, "warning", lambda message, **attrs: warned.append(message))
    each_frame, ctx, states, render, _ = a_scene_render()
    acquire_texture = ctx.gpu_limited_access.acquire_texture

    def refusing_the_atlas(width: int, height: int, texture_format: str, *rest: Any, **keywords: Any) -> Any:
        if (width, texture_format) == (CARD_SHADOW_ATLAS_SIZE, CARD_SHADOW_ATLAS_FORMAT):
            raise RuntimeError(f"the GPU refused a {texture_format} texture")
        return acquire_texture(width, height, texture_format, *rest, **keywords)

    monkeypatch.setattr(ctx.gpu_limited_access, "acquire_texture", refusing_the_atlas)
    room = the_lit_room_with_a_presenter(tmp_path)
    states.waiting.append(SceneState(room))
    each_frame(ctx)
    states.waiting.append(SceneState(room))
    each_frame(ctx)

    assert kernel_labeled(ctx, "scene-render-card-shadows").draws == []
    assert len(render.writes) == 2, "the node keeps drawing"
    assert warned == ["Scene Render draws its camera cards without shadows: the GPU refused a rg16_float texture"]
    held = [texture for texture in ctx.gpu_limited_access.acquired if texture.width == CARD_SHADOW_ATLAS_SIZE]
    assert all(texture.closed for texture in held), "the depth attachment acquired first is let go"


def test_shadows_whose_turning_off_is_refused_keep_the_card_shadow_atlas_the_color_pass_still_reads(tmp_path: Path):
    shadows = ValueInput(True)
    each_frame, ctx, states, _, _ = a_scene_render(shadows=shadows)
    states.waiting.append(SceneState(the_lit_room_with_a_presenter(tmp_path)))
    each_frame(ctx)
    color_kernel = ctx.gpu_full_access.kernels[0]
    atlas = color_kernel.draws[-1]["bindings"][CARD_SHADOW_ATLAS_BINDING]
    assert atlas.width == CARD_SHADOW_ATLAS_SIZE

    shadows.value = False
    ctx.gpu_limited_access.refusing = CARD_SHADOW_ATLAS_FORMAT  # The one-texel picture bound in its place.
    each_frame(ctx)
    assert color_kernel.draws[-1]["bindings"][CARD_SHADOW_ATLAS_BINDING] is atlas
    assert not atlas.closed

    shadows.value = True
    each_frame(ctx)
    shadows.value = False
    each_frame(ctx)
    assert color_kernel.draws[-1]["bindings"][CARD_SHADOW_ATLAS_BINDING].width == 1
    assert atlas.closed, "let go of once what replaces it is in hand"
