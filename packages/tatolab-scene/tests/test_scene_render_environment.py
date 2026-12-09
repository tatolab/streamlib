# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene Render node lights a stage's dome light from its image: it draws the image into a
cube turned as the dome is, prefilters it on the GPU into the reflections and irradiance cubes
the colour pass binds, once when the stage is taken up and again only when the image or the
dome's turn changes, and binds small placeholders while there is none. Each image its materials
read is drawn into a texture with a mip chain the engine fills."""

from __future__ import annotations

import struct
from pathlib import Path

import pytest
import tatolab.scene.scene_render_environment
from scene_render_stand_ins import (
    THE_FLOOR_RAISED,
    a_scene_render,
    image_copy_draws,
    the_room,
)
from test_scene_render_float_textures import a_floor_reading, a_png_texel_of
from tatolab.scene import SceneState, _native
from tatolab.scene.scene_render_frame_passes import BACKDROP_BINDING
from tatolab.scene.scene_render_environment import (
    CUBE_FACES,
    IRRADIANCE_SIDE,
    PLACEHOLDER_SIDE,
    SPECULAR_LEVELS,
    SPECULAR_SIDE,
    level_roughness,
    source_side_for,
)

A_ROOM_LIT_BY_A_SKY_USDA = """#usda 1.0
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

    def DomeLight "Sky"
    {
        asset inputs:texture:file = @./sky.hdr@
    }
}
"""

THE_SKY_TURNED = """#usda 1.0

over "World"
{
    over "Sky"
    {
        float3 xformOp:rotateXYZ = (0, 90, 0)
        uniform token[] xformOpOrder = ["xformOp:rotateXYZ"]
    }
}
"""


def a_radiance_hdr(width: int, height: int) -> bytes:
    """A flat Radiance HDR image of `width` x `height`, every texel (4, 2, 1)."""
    header = f"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y {height} +X {width}\n".encode()
    return header + bytes([128, 64, 32, 131]) * (width * height)


def a_room_lit_by_a_sky(tmp_path: Path) -> Path:
    (tmp_path / "sky.hdr").write_bytes(a_radiance_hdr(64, 32))
    room = tmp_path / "lit room.usda"
    room.write_text(A_ROOM_LIT_BY_A_SKY_USDA)
    return room


def kernel_labelled(ctx, name: str):
    (kernel,) = [
        kernel
        for kernel in ctx.gpu_full_access.kernels
        if kernel.arguments["label"] == f"scene-render-environment-{name}"
    ]
    return kernel


def the_colour_bindings(ctx) -> dict:
    return ctx.gpu_full_access.kernels[0].draws[-1]["bindings"]


def test_a_dome_lights_the_colour_pass_from_cubes_prefiltered_from_its_image(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(a_room_lit_by_a_sky(tmp_path))))
    each_frame(ctx)

    assert not ctx.not_ready, ctx.not_ready
    image_to_cube = kernel_labelled(ctx, "image-to-cube")
    source_side = source_side_for(64)
    assert [draw["color_target_array_layers"] for draw in image_to_cube.draws] == [
        [face] for face in range(CUBE_FACES)
    ]
    (source,) = {id(draw["color_targets"][0]): draw["color_targets"][0] for draw in image_to_cube.draws}.values()
    assert (source.cube, source.width, source.mip_level_count) == (True, source_side, source_side.bit_length())
    assert source.fills == 1, "the prefilter reads the source's filled chain"
    image = image_to_cube.draws[0]["bindings"]["image"]
    assert (image.width, image.height, image.format) == (64, 32, "rgba16_float")
    assert image.pixels[0, 0].tolist() == [4.0, 2.0, 1.0, 1.0]
    # Each face's draw carries the turn into the image, unturned here, and its face.
    unpacked = struct.unpack("<12f2I", image_to_cube.draws[3]["push_constants"])
    assert unpacked[:12] == (1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0)
    assert unpacked[12:] == (3, 0)

    specular_draws = kernel_labelled(ctx, "specular").draws
    assert [(draw["color_target_mip_levels"], draw["color_target_array_layers"]) for draw in specular_draws] == [
        ([level], [face]) for level in range(SPECULAR_LEVELS) for face in range(CUBE_FACES)
    ]
    assert [struct.unpack("<IffI", draw["push_constants"])[1] for draw in specular_draws[::CUBE_FACES]] == [
        pytest.approx(level_roughness(level)) for level in range(SPECULAR_LEVELS)
    ]
    assert level_roughness(0) == 0.0 and level_roughness(SPECULAR_LEVELS - 1) == 1.0
    assert [draw["extent"] for draw in specular_draws[::CUBE_FACES]] == [
        (SPECULAR_SIDE >> level, SPECULAR_SIDE >> level) for level in range(SPECULAR_LEVELS)
    ]
    bound = the_colour_bindings(ctx)
    specular, irradiance = bound["environment_specular"], bound["environment_irradiance"]
    assert specular is specular_draws[0]["color_targets"][0]
    assert (specular.cube, specular.width, specular.mip_level_count) == (True, SPECULAR_SIDE, SPECULAR_LEVELS)
    assert (irradiance.cube, irradiance.width) == (True, IRRADIANCE_SIDE)
    assert len(kernel_labelled(ctx, "irradiance").draws) == CUBE_FACES
    assert len(kernel_labelled(ctx, "dfg").draws) == 1
    assert image.closed, "only the cubes the colour pass and the tone map read are kept"
    assert not specular.closed and not irradiance.closed and not source.closed
    (tone_map,) = [
        draw
        for kernel in ctx.gpu_full_access.kernels
        if kernel.arguments["label"] == "scene-render-tone-map"
        for draw in kernel.draws
    ]
    assert tone_map["bindings"][BACKDROP_BINDING] is source, "the backdrop is the image's own cube"
    assert "environment_specular" not in ctx.gpu_full_access.kernels[1].draws[-1]["bindings"]


def test_the_cubes_are_made_again_only_when_the_dome_turns(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    room = str(a_room_lit_by_a_sky(tmp_path))
    states.waiting.append(SceneState(room))
    each_frame(ctx)
    each_frame(ctx)
    states.waiting.append(SceneState(room, THE_FLOOR_RAISED))
    each_frame(ctx)

    image_to_cube = kernel_labelled(ctx, "image-to-cube")
    assert len(image_to_cube.draws) == CUBE_FACES, "no frame and no moved prim prefilters again"
    first = the_colour_bindings(ctx)["environment_specular"]

    states.waiting.append(SceneState(room, THE_SKY_TURNED))
    each_frame(ctx)

    assert len(image_to_cube.draws) == 2 * CUBE_FACES
    turned = struct.unpack("<12f2I", image_to_cube.draws[-1]["push_constants"])
    assert [round(value, 4) + 0.0 for value in turned[:12]] == [
        0.0, 0.0, -1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0,
    ]
    assert first.closed
    assert the_colour_bindings(ctx)["environment_specular"] is not first
    assert len(kernel_labelled(ctx, "dfg").draws) == 1, "the table is drawn once for the node"


def test_a_stage_without_a_dome_image_binds_placeholders_and_prefilters_nothing(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)

    bound = the_colour_bindings(ctx)
    assert bound["environment_specular"] is bound["environment_irradiance"]
    assert (bound["environment_specular"].cube, bound["environment_specular"].width) == (True, PLACEHOLDER_SIDE)
    assert len(kernel_labelled(ctx, "placeholder").draws) == CUBE_FACES
    assert kernel_labelled(ctx, "image-to-cube").draws == []


def test_a_dome_image_the_gpu_refuses_is_warned_about_and_the_scene_is_still_drawn(
    tmp_path: Path, monkeypatch
):
    warned: "list[str]" = []
    monkeypatch.setattr(
        tatolab.scene.scene_render_environment.log, "warning", lambda message, **attrs: warned.append(message)
    )
    each_frame, ctx, states, render, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    ctx.gpu_limited_access.refusing = "rgba16_float"
    states.waiting.append(SceneState(str(a_room_lit_by_a_sky(tmp_path))))
    each_frame(ctx)
    each_frame(ctx)

    assert not ctx.not_ready, ctx.not_ready
    assert len(render.writes) == 3
    assert len(warned) == 1 and "sky.hdr" in warned[0], warned
    assert the_colour_bindings(ctx)["environment_specular"].width == PLACEHOLDER_SIDE


def test_each_image_is_drawn_into_a_full_chain_the_engine_fills_once(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    room = str(a_floor_reading(tmp_path, "plain.png", a_png_texel_of((255, 51, 0, 255))))
    states.waiting.append(SceneState(room))
    each_frame(ctx)
    states.waiting.append(SceneState(room, THE_FLOOR_RAISED))
    each_frame(ctx)

    (copied,) = image_copy_draws(ctx)
    (chained,) = copied["color_targets"]
    assert copied["color_target_mip_levels"] == [0]
    assert chained is the_colour_bindings(ctx)["images"][0] is the_colour_bindings(ctx)["clamped_images"][0]
    assert copied["bindings"]["staged_image"].closed, "the written image is let go once copied"
    levels = max(chained.width, chained.height).bit_length()
    assert (chained.mip_level_count, chained.fills) == (levels, 0 if levels == 1 else 1)
    samplers = ctx.gpu_full_access.kernels[0].arguments["samplers"]
    for binding, address in (("images", "repeat"), ("clamped_images", "clamp_to_edge")):
        assert samplers[binding]["mipmap"] == "linear" and samplers[binding]["anisotropy"] > 1
        assert samplers[binding]["address"] == address
