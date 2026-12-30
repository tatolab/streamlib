# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render reads the shadows with the shader a project names, on every surface, a MaterialX
one too, keeps the camera cards' own, and draws the built-in shadows while the project's is not
ready or cannot be drawn with, saying why."""

from __future__ import annotations

import shutil
import subprocess
from pathlib import Path
from typing import Any

import pytest
from scene_render_stand_ins import (
    RequestedKernelStandIn,
    ValueInput,
    a_scene_render,
    kernel_labeled,
    matte_kernel,
    the_room,
)
from tatolab.scene import SceneState, scene_render_own_shader
from tatolab.scene.scene_render_frame_passes import HDR_COLOR_FORMAT
from tatolab.scene.scene_render_own_shadows import (
    OWN_SHADOW_SIGNATURE,
    SHADOW_READ_AFTER_THE_OWN_SLANG,
    SHADOW_READ_BEFORE_THE_OWN_SLANG,
    OwnShadowsOfMaterials,
)
from tatolab.scene.scene_render_own_shader import numbered
from tatolab.scene.scene_render_shaders import SCENE_RENDER_SHADOW_READ_SLANG

#: Calls everything Scene Render gives an own shadow shader, with a helper and a constant whose
#: names Scene Render uses for its own.
A_SHADER = """static const uint FILTER_SAMPLES = 3u;
float lit_at(float2 at, float depth) { return frac(at.x + at.y) < 0.5 ? 1.0 : depth * 0.0; }
float shadow(ShadowedPoint point) {
    float hard = 0.0;
    for (uint index = 0u; index < FILTER_SAMPLES; index++) hard += lit_at_offset(point, float2(float(index), 0.0));
    hard = step(0.5, hard / float(FILTER_SAMPLES));
    float gap = point.depth - caster_depth_at_offset(point, float2(0.0, 0.0));
    float stripes = lit_at(point.position.xz / max(shadow_texel_width(point), 1e-4), gap);
    if (point.light > 6u) return built_in_shadow(point);
    if (dot(point.normal, point.towards_the_light) < 0.0 && point.softness > 0.0) return -1.0;
    return max(hard, 0.5 * stripes);
}
"""
A_SHADER_READING_NOTHING = "float shadow(ShadowedPoint point) { return 0.5; }\n"


class AProjectsShader:
    """A Scene Render whose project holds a shadow shader it names, with what it warned."""

    def __init__(self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch, text: str = A_SHADER, room: "Path | None" = None,
                 traces_rays: bool = False) -> None:
        self.said: "list[str]" = []
        monkeypatch.setattr(scene_render_own_shader.log, "warning", lambda message, **attrs: self.said.append(message))
        monkeypatch.setattr(scene_render_own_shader.log, "info", lambda message, **attrs: None)
        monkeypatch.setattr(scene_render_own_shader, "LOOKED_AT_EVERY_SECONDS", 0.0)
        self.file = tmp_path / "project" / "shadow.slang"
        self.file.parent.mkdir()
        self.file.write_text(text)
        found = scene_render_own_shader.shader_file
        monkeypatch.setattr(
            scene_render_own_shader, "shader_file", lambda name, _directory: found(name, str(self.file.parent))
        )
        self.named = ValueInput("shadow.slang")
        self.each_frame, self.ctx, states, self.render, _ = a_scene_render(shadow_shader=self.named, traces_rays=traces_rays)
        states.waiting.append(SceneState(str(room or the_room(tmp_path))))

    @property
    def asked_for(self) -> "list[Any]":
        requested = self.ctx.gpu_limited_access.requested
        return [request for request in requested if request.arguments["label"] == "scene-render own shadows"]

    @property
    def built_in(self) -> Any:
        return matte_kernel(self.ctx)


def test_the_surfaces_read_the_shadows_with_the_project_s_shader_once_its_kernel_is_built(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    project = AProjectsShader(tmp_path, monkeypatch)
    project.each_frame(project.ctx)
    drawn_before = len(project.built_in.draws)
    assert drawn_before > 0, "the built-in shadows draw while it is building"

    (request,) = project.asked_for
    own = request.build()
    project.each_frame(project.ctx)

    assert len(project.built_in.draws) == drawn_before
    assert len(own.draws) == drawn_before
    assert set(own.draws[0]["bindings"]) == set(project.built_in.draws[0]["bindings"])
    formats = [HDR_COLOR_FORMAT]
    assert request.arguments["color_attachment_formats"] == formats
    assert request.arguments["samplers"] == project.built_in.arguments["samplers"]
    assert project.said == []

    project.named.value = ""
    project.each_frame(project.ctx)
    assert (len(own.draws), len(project.built_in.draws)) == (drawn_before, 2 * drawn_before)


def test_one_that_does_not_compile_is_named_with_why_and_the_built_in_shadows_draw(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    project = AProjectsShader(tmp_path, monkeypatch, "float shadow(ShadowedPoint point) { nonsense }\n")
    project.each_frame(project.ctx)
    (refused,) = project.asked_for
    refused.state, refused.refusal = "refused", "shadow.slang(1): error: nonsense"
    project.each_frame(project.ctx)
    project.each_frame(project.ctx)

    assert project.said == [
        "Scene Render draws its built-in shadows: shadow.slang does not compile: shadow.slang(1): error: nonsense"
    ]
    assert len(project.render.writes) == 3

    project.file.write_text("Sampler2D noise;\n" + A_SHADER)
    project.each_frame(project.ctx)
    own = project.asked_for[1].build()
    own.binding_names = [*own.binding_names, "noise"]
    project.each_frame(project.ctx)
    assert project.said[-1].endswith("shadow.slang reads noise, which Scene Render does not hand it")
    assert own.draws == []

    project.file.write_text("float light() { return 1.0; }")
    project.each_frame(project.ctx)
    assert f"holds no function `{OWN_SHADOW_SIGNATURE}`" in project.said[-1]


class AMaterialsKernels:
    """The kernels one surface asks for with the project's own shadows."""

    def __init__(self) -> None:
        self.said: "list[str]" = []
        self.requested: "list[RequestedKernelStandIn]" = []
        self.shadows = OwnShadowsOfMaterials(self.said.append)

    def request_graphics_kernel(self, **arguments: Any) -> RequestedKernelStandIn:
        self.requested.append(RequestedKernelStandIn(arguments))
        return self.requested[-1]

    def drawn_with(self, shadow_read: "str | None", *surfaces: str) -> "list[Any]":
        """What each of `surfaces` draws with in one frame that follows `shadow_read`."""
        self.shadows.follow(shadow_read)
        return [
            self.shadows.kernel(self, surface, "built in", lambda read, surface=surface: f"{surface} lit by {read}", {"label": surface})
            for surface in surfaces
        ]


def test_a_material_draws_with_the_kernel_before_until_the_one_with_the_new_shadows_is_built():
    materials = AMaterialsKernels()
    assert materials.drawn_with(None, "wood") == ["built in"]
    assert materials.requested == [], "with none followed nothing is built"

    assert materials.drawn_with("stripes", "wood") == ["built in"]
    assert materials.requested == [], "the frame the matte kernel changes in writes no other shader"
    assert materials.drawn_with("stripes", "wood") == ["built in"]
    assert materials.requested[0].arguments["fragment_source"] == "wood lit by stripes"
    stripes = materials.requested[0].build()
    assert materials.drawn_with("stripes", "wood") == [stripes]

    for _ in range(2):
        assert materials.drawn_with("dots", "wood") == [stripes], "an edit draws with the shadows before it until it is built"
    dots = materials.requested[1].build()
    for _ in range(2):
        assert materials.drawn_with("dots", "wood") == [dots]
    assert len(materials.requested) == 2

    for _ in range(2):
        materials.drawn_with("broken", "wood")
    materials.requested[2].state, materials.requested[2].refusal = "refused", "no"
    assert materials.drawn_with("broken", "wood") == ["built in"]
    assert materials.said == [
        "Scene Render draws the built-in shadows on wood: the project's own do not compile into its shader: no"
    ]

    assert materials.drawn_with(None, "wood") == ["built in"]


def test_one_material_s_shader_is_written_a_frame_and_all_of_them_change_in_one_frame():
    materials = AMaterialsKernels()
    materials.drawn_with("stripes", "wood", "glass", "brass")
    for written in range(1, 4):
        assert materials.drawn_with("stripes", "wood", "glass", "brass") == ["built in"] * 3
        assert len(materials.requested) == written
        if written < 3:
            materials.requested[-1].build()
    assert materials.drawn_with("stripes", "wood", "glass", "brass") == ["built in"] * 3, "brass is still building"

    materials.requested[2].state, materials.requested[2].refusal = "refused", "no"
    wood, glass = (materials.requested[index].kernel() for index in range(2))
    assert materials.drawn_with("stripes", "wood", "glass", "brass") == [wood, glass, "built in"]
    assert len(materials.said) == 1

    assert materials.drawn_with("stripes", "wood", "glass", "brass", "steel") == [wood, glass, "built in", "built in"]
    steel = materials.requested[3].build()
    assert materials.drawn_with("stripes", "wood", "glass", "brass", "steel") == [wood, glass, "built in", steel]
    assert len(materials.requested) == 4, "each is asked for once"


def test_a_material_whose_shader_cannot_be_written_with_the_shadows_draws_the_built_in_ones():
    said: "list[str]" = []
    shadows, tried = OwnShadowsOfMaterials(said.append), []

    def fragment_reading(shadow_read: str) -> str:
        tried.append(shadow_read)
        raise KeyError("no image grain")

    for _ in range(4):
        shadows.follow("// the project's")
        assert shadows.kernel(None, "wood", "built in", fragment_reading, {"label": "wood"}) == "built in"
    assert len(tried) == len(said) == 1, "asked once for each text"
    assert "on wood" in said[0] and "no image grain" in said[0]
    for _ in range(2):
        shadows.follow("// another")
        shadows.kernel(None, "wood", "built in", fragment_reading, {"label": "wood"})
    assert len(tried) == 2


def test_only_the_scene_s_shadows_are_read_otherwise_and_the_cards_as_ever(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    own = SHADOW_READ_BEFORE_THE_OWN_SLANG + A_SHADER_READING_NOTHING + SHADOW_READ_AFTER_THE_OWN_SLANG
    cards = SCENE_RENDER_SHADOW_READ_SLANG[SCENE_RENDER_SHADOW_READ_SLANG.index("    uint card_atlas_width") :]

    assert own.endswith(cards)
    assert "lit *= soft_shadow_over(true, " in cards
    built_in = AProjectsShader(tmp_path, monkeypatch).built_in.arguments["fragment_source"]
    assert SCENE_RENDER_SHADOW_READ_SLANG in built_in, "with none given the shader is as it was"


def test_the_matte_kernels_choose_samplers_only_for_the_images_their_shader_reads(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    """The compiler drops an image the shader never reads, and a sampler for one it dropped is
    refused, which stops Scene Render as it starts: a matte surface mirrors neither the
    environment nor the dome's suns."""
    chosen = AProjectsShader(tmp_path, monkeypatch).built_in.arguments["samplers"]

    assert set(chosen) == {"images", "clamped_images", "shadow_atlas"}


def compiled(source: str, folder: Path) -> "subprocess.CompletedProcess[str]":
    """slangc's word on the fragment stage `source`."""
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc compiles the shader")
    (folder / "own.slang").write_text(source)
    return subprocess.run(
        [slangc, "own.slang", "-entry", "main", "-stage", "fragment", "-target", "spirv", "-o", "own.spv"],
        cwd=folder,
        capture_output=True,
        text=True,
    )


def the_matte_fragment_reading(text: str, tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> str:
    """The matte surfaces' fragment stage a Scene Render asks for with the project's shader `text`."""
    project = AProjectsShader(tmp_path, monkeypatch, text)
    project.each_frame(project.ctx)
    (request,) = project.asked_for
    return request.arguments["fragment_source"]


@pytest.mark.parametrize("text", [A_SHADER, A_SHADER_READING_NOTHING])
def test_a_shader_compiles_into_the_matte_surfaces_with_the_shadow_atlas_still_bound(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, text: str
):
    whole = compiled(the_matte_fragment_reading(text, tmp_path, monkeypatch), tmp_path)
    assert whole.returncode == 0, whole.stderr
    named = b"\0shadow_atlas\0"  # Whole, or the camera cards' own atlas would do.
    assert named in (tmp_path / "own.spv").read_bytes(), "its sampler is refused where nothing reads it"


def test_an_error_names_its_own_line(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    text = A_SHADER.replace("point.position.xz", "point.place.xz")
    broken = compiled(the_matte_fragment_reading(text, tmp_path, monkeypatch), tmp_path)
    assert broken.returncode != 0
    assert "8" in broken.stderr.split("shadow.slang", 1)[1][:8]


def test_a_shader_compiles_into_a_preview_surface_s_materialx_shader(tmp_path: Path):
    pytest.importorskip("MaterialX")
    from dataclasses import replace

    from tatolab.scene.preview_surface_materialx import generated_preview_surface_shader
    from tatolab.scene.scene_render_materialx import BINDINGS
    from tatolab.scene.scene_render_surface_shaders import preview_surface_fragment

    read = SHADOW_READ_BEFORE_THE_OWN_SLANG + numbered(A_SHADER, "shadow.slang") + SHADOW_READ_AFTER_THE_OWN_SLANG
    fragment = preview_surface_fragment(
        generated_preview_surface_shader((), False), replace(BINDINGS, shadow_read=read)
    )
    whole = compiled(fragment, tmp_path)
    assert whole.returncode == 0, whole.stderr
