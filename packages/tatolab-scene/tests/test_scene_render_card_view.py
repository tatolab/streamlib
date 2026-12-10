# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render's scene-linear picture holds each pixel a camera card covers as its own picture
shows it, taken back through the inverse of the view the picture is shown through, so the view
gives the presenter back as they arrived; while that inverse is built, or where it is refused,
the card is decoded to light as before."""

from __future__ import annotations

import struct
from pathlib import Path

import numpy
import PyOpenColorIO as OCIO
import pytest
from scene_render_stand_ins import ValueInput, a_scene_render, kernel_labelled, the_room
from tatolab.stream.colour_config import DEFAULT_DISPLAY, DEFAULT_VIEW, STUDIO_CONFIG

from tatolab.scene import SceneState, scene_render_card_view
from tatolab.scene.scene_render_card_view import inverse_of_the_view
from tatolab.scene.scene_render_frame_passes import TONE_MAP_PUSH_CONSTANT_FORMAT, create_tone_map_kernel
from tatolab.scene.scene_render_targets import SCENE_LINEAR_COLOUR

#: Colours a card shows, in 8-bit sRGB: skin, greys, near white and saturated primaries.
CARD_COLOURS = [
    (224, 172, 140), (141, 85, 36), (128, 128, 128), (40, 40, 40), (235, 235, 235),
    (200, 40, 40), (40, 160, 60), (50, 80, 200), (255, 255, 255), (0, 0, 0),
]


def card_view_requests(ctx):
    return [request for request in ctx.gpu_limited_access.requested if request.arguments["label"] == "scene-render-card-view"]


def card_through_the_view(ctx) -> float:
    linear_draw = kernel_labelled(ctx, "scene-render-scene-linear").draws[-1]
    return struct.unpack(TONE_MAP_PUSH_CONSTANT_FORMAT, linear_draw["push_constants"])[3]


def test_a_card_colour_through_the_inverse_and_then_the_view_comes_back_within_one_level():
    config = OCIO.Config.CreateFromFile(STUDIO_CONFIG)
    view = OCIO.DisplayViewTransform(src=SCENE_LINEAR_COLOUR.space, display=DEFAULT_DISPLAY, view=DEFAULT_VIEW)
    inverse = config.getProcessor(inverse_of_the_view(DEFAULT_DISPLAY, DEFAULT_VIEW)).getDefaultCPUProcessor()
    forward = config.getProcessor(view).getDefaultCPUProcessor()
    shown = numpy.array(CARD_COLOURS, dtype=numpy.float32) / 255.0
    light = numpy.ascontiguousarray(shown.copy())
    inverse.applyRGB(light)
    # Held in 16-bit float, as the scene-linear picture is.
    back = numpy.ascontiguousarray(light.astype(numpy.float16).astype(numpy.float32))
    forward.applyRGB(back)

    assert numpy.abs(back - shown).max() * 255.0 <= 1.0
    assert light.min() < 0.0, "saturated green's light lies past Rec.709, which the picture keeps"


def test_the_scene_linear_tone_map_takes_a_covered_pixel_whole_from_the_inverse_after_its_blend():
    made: "list[dict]" = []

    class Gpu:
        def create_graphics_kernel(self, **arguments):
            made.append(arguments)

    create_tone_map_kernel(Gpu(), "rgba16_float", scene_linear=True)
    create_tone_map_kernel(Gpu(), "rgba8_unorm")
    linear, mapped = (arguments["fragment_source"] for arguments in made)

    blend = linear.index("float3 mapped = lerp(pbr_neutral(exposed), video, shown_as_it_arrives);")
    taken_whole = linear.index("if (card.a > 0.0) mapped = card.rgb / card.a;")
    assert blend < taken_whole, "the inverse replaces the blended pixel, so the set is not mixed in twice"
    assert "Sampler2D card_light;" in linear and "Sampler2D card_light;" not in mapped
    assert "    if (SCENE_LINEAR) return c;\n" in linear, "negative channels kept"


def test_until_the_inverse_is_built_the_card_is_decoded_to_light(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)

    (requested,) = card_view_requests(ctx)
    assert "picture = float4(picture.rgb / coverage, 1.0);" in requested.arguments["fragment_source"], (
        "Scene Render's own picture is read as premultiplied"
    )
    assert card_through_the_view(ctx) == 0.0
    assert ctx.not_ready == [], "Scene Render still hands its pictures on"


def test_once_built_the_scene_linear_picture_reads_its_cards_through_the_inverse(tmp_path: Path):
    each_frame, ctx, states, render, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    card_view = card_view_requests(ctx)[0].build()
    each_frame(ctx)

    (card_draw,) = card_view.draws
    (card_light,) = card_draw["color_targets"]
    assert card_light.format == "rgba16_float"
    assert card_draw["bindings"]["ocio_picture"].surface_id == render.writes[-1].surface_id, "Scene Render's own picture"
    linear_draw = kernel_labelled(ctx, "scene-render-scene-linear").draws[-1]
    assert linear_draw["bindings"]["card_light"] is card_light
    assert card_through_the_view(ctx) == 1.0
    (batch,) = ctx.gpu_limited_access.batches[-1:]
    assert batch.index(card_view) < batch.index(kernel_labelled(ctx, "scene-render-scene-linear"))


def test_a_refused_inverse_is_warned_about_once_and_the_card_decoded_to_light(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    warned: "list[str]" = []
    monkeypatch.setattr(scene_render_card_view.log, "warning", warned.append)
    each_frame, ctx, states, render, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    (requested,) = card_view_requests(ctx)
    requested.state, requested.refusal = "refused", "the shader does not compile"
    each_frame(ctx)
    each_frame(ctx)

    assert warned == [
        "Scene Render hands nothing on: the GPU refused its transform: the shader does not compile; its cards are "
        "decoded to light"
    ]
    assert card_through_the_view(ctx) == 0.0 and len(render.writes) == 3


def test_a_view_the_config_does_not_hold_is_warned_about_once(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    warned: "list[str]" = []
    monkeypatch.setattr(scene_render_card_view.log, "warning", warned.append)
    each_frame, ctx, states, _, _ = a_scene_render(shown_through_view=ValueInput("No such view"))
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    each_frame(ctx)

    assert len(warned) == 1 and "No such view" in warned[0], warned
    assert card_view_requests(ctx) == [] and card_through_the_view(ctx) == 0.0


def test_a_new_view_asks_for_its_own_inverse_without_restarting(tmp_path: Path):
    view = ValueInput(DEFAULT_VIEW)
    each_frame, ctx, states, _, _ = a_scene_render(shown_through_view=view)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    view.value = "Un-tone-mapped"
    each_frame(ctx)

    assert len(card_view_requests(ctx)) == 2
