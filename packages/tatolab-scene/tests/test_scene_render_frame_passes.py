# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render draws each picture as passes submitted together: the scene's depth and normals,
its light into a 16-bit float target, and a tone map by exposure into the 8-bit sRGB picture
handed on; each pass reports the GPU's time under its name."""

from __future__ import annotations

import math
import struct
from pathlib import Path
from typing import Any

import pytest
from scene_render_stand_ins import (
    ContextStandIn,
    EditorViewInputs,
    GraphicsDrawBatchStandIn,
    TextureStandIn,
    a_camera_at,
    a_scene_render,
    kernel_labelled,
    the_room,
)
from tatolab.scene import SceneState
from tatolab.scene.scene_render_frame_passes import (
    BACKDROP_BINDING,
    BLOOM_BINDING,
    FLOAT32_LARGEST,
    HDR_COLOUR_BINDING,
    LIGHT_WRAP_BINDING,
    SHOWN_AS_IT_ARRIVES_BINDING,
    TONE_MAP_PUSH_CONSTANT_FORMAT,
    Backdrop,
    FramePass,
    PassTargets,
    draw_the_passes,
    tone_map_push_constants,
)


def handed_on(ctx: ContextStandIn, texture: TextureStandIn) -> bool:
    """Whether `texture` is one of the node's output pools', which its pictures are handed on in."""
    return any(
        texture is pooled
        for _, textures, _ in ctx.gpu_limited_access.pools.values()
        for pooled in textures
    )


def test_the_colour_pass_draws_light_the_tone_map_turns_into_the_picture(tmp_path: Path):
    each_frame, ctx, states, render, depth = a_scene_render(exposure=2.0)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)

    colour_kernel, depth_kernel, _, tone_map_kernel = ctx.gpu_full_access.kernels[:4]
    assert tone_map_kernel.arguments["color_attachment_formats"] == ["rgba8_unorm"]
    (prepass,) = depth_kernel.draws
    (colour,) = colour_kernel.draws
    (tone_map,) = tone_map_kernel.draws
    nearness, normals = prepass["color_targets"]
    assert (nearness.format, normals.format) == ("r32_float", "rgba16_float")
    light, shown_as_it_arrives = colour["color_targets"]
    assert (light.format, shown_as_it_arrives.format) == ("rgba16_float", "rgba8_unorm")
    assert prepass["depth_target"] is colour["depth_target"], "one depth attachment, cleared by each"
    backdrop = tone_map["bindings"].pop(BACKDROP_BINDING)
    assert tone_map["bindings"] == {
        HDR_COLOUR_BINDING: light,
        SHOWN_AS_IT_ARRIVES_BINDING: shown_as_it_arrives,
        BLOOM_BINDING: light,
        LIGHT_WRAP_BINDING: light,
    }, "without bloom or light wrap the tone map binds a texture it holds and adds nothing, at a strength of 0"
    assert backdrop.cube, "a room without a dome's image binds the placeholder cube"
    (picture,) = tone_map["color_targets"]
    assert picture.format == "rgba8_unorm" and handed_on(ctx, picture)
    assert len(render.writes) == 1
    assert tone_map["vertex_count"] == 3 and tone_map["extent"] == (64, 32)
    numbers = struct.unpack(TONE_MAP_PUSH_CONSTANT_FORMAT, tone_map["push_constants"])
    assert numbers[:3] == (2.0, 0.0, 0.0)
    assert numbers[4:7] == (0.0, 0.0, 0.0), "no dome's image, so nothing is laid behind the room"
    assert ctx.gpu_limited_access.copies[-1][0] == nearness.surface_id, "depth is the prepass's"
    assert len(depth.writes) == 1


def test_an_exposure_past_what_a_float_holds_tone_maps_as_the_brightest(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render(exposure=1e40)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)

    (tone_map,) = ctx.gpu_full_access.kernels[3].draws
    exposure = struct.unpack(TONE_MAP_PUSH_CONSTANT_FORMAT, tone_map["push_constants"])[0]
    assert math.isclose(exposure, FLOAT32_LARGEST, rel_tol=1e-6)


def test_the_tone_map_lays_a_backdrop_behind_by_its_radiance_and_rays():
    rays = ((0.0, 0.0, -1.0), (0.5, 0.0, 0.0), (0.0, 0.25, 0.0))
    backdrop = Backdrop(cube=None, radiance=(2.0, 1.0, 1e40), rays=rays)
    numbers = struct.unpack(TONE_MAP_PUSH_CONSTANT_FORMAT, tone_map_push_constants(1.0, backdrop=backdrop))

    assert numbers[4:6] == (2.0, 1.0)
    assert numbers[6] == 60000.0, "a radiance past the brightest a 16-bit float holds is held to it"
    assert numbers[8:20] == (0.0, 0.0, -1.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.25, 0.0, 0.0)
    nothing_behind = struct.unpack(TONE_MAP_PUSH_CONSTANT_FORMAT, tone_map_push_constants(1.0))
    assert nothing_behind[4:] == (0.0,) * 16, "without a dome nothing is laid behind"


def test_each_pass_reports_the_gpus_time_under_its_name(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)

    timed = dict(ctx.timings)
    for name in ("depth and normals", "colour"):
        assert timed[name] == GraphicsDrawBatchStandIn.DRAW_MS, name
    assert timed["tone map"] == 2 * GraphicsDrawBatchStandIn.DRAW_MS, "the tone map and its scene-linear twin"


def test_the_editor_view_is_tone_mapped_into_its_own_picture_and_reports_no_pass_times(tmp_path: Path):
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 3.0, 3.0), (0.0, 0.0, 0.0))
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)

    colour_kernel, depth_kernel, _, tone_map_kernel = ctx.gpu_full_access.kernels[:4]
    scan_kernel = kernel_labelled(ctx, "scene-render-occlusion-scan")
    smoothing_kernel = kernel_labelled(ctx, "scene-render-occlusion-smoothing")
    assert ctx.gpu_limited_access.batches == [
        [depth_kernel, scan_kernel, smoothing_kernel, colour_kernel, tone_map_kernel, kernel_labelled(ctx, "scene-render-scene-linear")],
        [colour_kernel, tone_map_kernel],
    ]
    editor_light, _ = colour_kernel.draws[-1]["color_targets"]
    assert (editor_light.width, editor_light.height) == (48, 36)
    (picture,) = tone_map_kernel.draws[-1]["color_targets"]
    assert handed_on(ctx, picture) and (picture.width, picture.height) == (48, 36)
    assert len(editor.editor_view.writes) == 1
    names = [name for name, _ in ctx.timings]
    assert names.count("colour") == 1, "the stage camera's picture alone reports its passes"


class RefusingGpu:
    """A GPU that hands out textures of each format but `refused`."""

    def __init__(self, refused: str) -> None:
        self.refused = refused
        self.handed_out: "list[HeldTexture]" = []

    def acquire_texture(self, width: int, height: int, texture_format: str, usage: "list[str]") -> "HeldTexture":
        if texture_format == self.refused:
            raise RuntimeError(f"the GPU refused a {texture_format} texture")
        texture = HeldTexture(width, height)
        self.handed_out.append(texture)
        return texture


class HeldTexture:
    def __init__(self, width: int, height: int) -> None:
        self.width, self.height, self.closed = width, height, False

    def close(self) -> None:
        self.closed = True


def test_pass_targets_refused_at_a_new_size_keep_what_they_held():
    targets = PassTargets({"a": ("rgba8_unorm", []), "b": ("rgba16_float", [])})
    gpu = RefusingGpu(refused="none")
    targets.fit(gpu, 8, 4)
    held = dict(targets.held)
    targets.fit(gpu, 8, 4)
    assert targets.held == held, "the same size acquires nothing"

    gpu.refused = "rgba16_float"
    try:
        targets.fit(gpu, 16, 4)
    except RuntimeError:
        pass
    else:
        raise AssertionError("a refusal raises")
    assert targets.held == held and targets.size == (8, 4)
    assert gpu.handed_out[-1].closed, "the texture acquired before the refusal is let go"
    assert not any(texture.closed for texture in held.values())


def test_a_batch_whose_queue_writes_no_timestamps_reports_no_pass_times():
    class UntimedBatch(GraphicsDrawBatchStandIn):
        def __exit__(self, *raised: object) -> None:
            super().__exit__(*raised)
            self.gpu_time_of_each_draw_ms = None

    class UntimedGpu:
        batches: "list[list[object]]" = []
        refusing = None

        def graphics_draw_batch(self) -> UntimedBatch:
            return UntimedBatch(self)

    class Kernel:
        def draw(self, **arguments: object) -> None:
            pass

    assert draw_the_passes(UntimedGpu(), [FramePass("one", Kernel(), {"bindings": {}})]) == []



def test_each_frame_also_hands_on_its_picture_scene_linear_named_as_linear_rec_709(tmp_path: Path):
    each_frame, ctx, states, render, _ = a_scene_render(exposure=2.0)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)

    scene_linear = kernel_labelled(ctx, "scene-render-scene-linear")
    tone_map = kernel_labelled(ctx, "scene-render-tone-map")
    assert scene_linear.arguments["color_attachment_formats"] == ["rgba16_float"]
    assert "static const bool SCENE_LINEAR = true;" in scene_linear.arguments["fragment_source"]
    assert "static const bool SCENE_LINEAR = false;" in tone_map.arguments["fragment_source"]
    (linear_draw,) = scene_linear.draws
    (mapped_draw,) = tone_map.draws
    card_light = linear_draw["bindings"].pop("card_light")
    assert linear_draw["bindings"] == mapped_draw["bindings"], "the same light, glow, backdrop and light wrap"
    assert card_light is mapped_draw["bindings"]["hdr_colour"], "bound, and unread, while no card light is drawn"
    assert linear_draw["push_constants"] == mapped_draw["push_constants"], "at the same exposure"
    (written,) = ctx.scene_linear.writes
    (picture,) = linear_draw["color_targets"]
    assert written.surface_id == picture.surface_id and picture.format == "rgba16_float"
    assert written.colour.space == "Linear Rec.709 (sRGB)" and written.colour.transfer == "linear"
    assert len(render.writes) == 1, "the display picture is handed on as before"


@pytest.mark.parametrize("scene_linear", [False, True], ids=["tone mapped", "scene linear"])
def test_the_scene_linear_variant_leaves_the_light_neither_tone_mapped_nor_encoded_and_both_compile(
    tmp_path: Path, scene_linear: bool
):
    import shutil
    import subprocess

    from tatolab.scene.scene_render_frame_passes import create_tone_map_kernel

    made: "list[dict[str, Any]]" = []
    create_tone_map_kernel(
        type("Gpu", (), {"create_graphics_kernel": lambda self, **arguments: made.append(arguments)})(),
        "rgba16_float",
        scene_linear=scene_linear,
    )
    (fragment,) = [arguments["fragment_source"] for arguments in made]
    assert "    if (SCENE_LINEAR) return colour;\n" in fragment, "the curve leaves the light"
    assert "    if (SCENE_LINEAR) return c;\n" in fragment, "the encoding leaves the light, negative channels too"
    assert f"static const bool SCENE_LINEAR = {'true' if scene_linear else 'false'};" in fragment
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc is not on PATH to compile the fragment with")
    (tmp_path / "fragment.slang").write_text(fragment)
    compiled = subprocess.run(
        [slangc, "fragment.slang", "-entry", "main", "-stage", "fragment", "-target", "spirv", "-o", "fragment.spv"],
        cwd=tmp_path,
        capture_output=True,
        text=True,
    )
    assert compiled.returncode == 0, compiled.stderr


def test_once_the_views_inverse_is_built_the_scene_linear_picture_reads_its_cards_through_it(tmp_path: Path):
    each_frame, ctx, states, render, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    (requested,) = [
        request for request in ctx.gpu_limited_access.requested if request.arguments["label"] == "scene-render-card-view"
    ]
    assert "ocio_transform" in requested.arguments["fragment_source"], "the inverse OCIO wrote"
    assert "picture = float4(picture.rgb / coverage, 1.0);" in requested.arguments["fragment_source"], (
        "Scene Render's own picture is read as premultiplied"
    )
    card_view = requested.build()
    each_frame(ctx)

    (card_draw,) = card_view.draws
    (card_light,) = card_draw["color_targets"]
    assert card_light.format == "rgba16_float"
    assert card_draw["bindings"]["ocio_picture"].surface_id == render.writes[-1].surface_id, "Scene Render's own picture"
    linear_draw = kernel_labelled(ctx, "scene-render-scene-linear").draws[-1]
    assert linear_draw["bindings"]["card_light"] is card_light
    assert struct.unpack(TONE_MAP_PUSH_CONSTANT_FORMAT, linear_draw["push_constants"])[3] == 1.0
    (batch,) = ctx.gpu_limited_access.batches[-1:]
    assert batch.index(card_view) < batch.index(kernel_labelled(ctx, "scene-render-scene-linear")), (
        "the card's light is drawn before the scene-linear picture reads it"
    )
