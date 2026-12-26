# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render finds the ambient occlusion with the shader a project names, follows its file as
it is edited, and draws with its own shader while the project's is not ready or cannot be drawn
with, saying why."""

from __future__ import annotations

import shutil
import subprocess
from pathlib import Path
from typing import Any

import pytest
from scene_render_stand_ins import ValueInput, a_scene_render, kernel_labeled, matte_kernel, the_room
from tatolab.scene import SceneState, scene_render_own_shader
from tatolab.scene.scene_render_occlusion import (
    AMBIENT_OCCLUSION_BINDING,
    NEARNESS_BINDING,
    OCCLUSION_FORMAT,
    OWN_OCCLUSION_AFTER_SLANG,
    OWN_OCCLUSION_BEFORE_SLANG,
    OWN_OCCLUSION_FUNCTION,
    OWN_OCCLUSION_SIGNATURE,
)
from tatolab.scene.scene_render_own_shader import OwnShaderPart

#: Calls everything Scene Render gives an own occlusion shader.
A_SHADER = """float ambient_occlusion(int2 pixel, float depth, float3 position, float3 normal) {
    float sky = saturate(dot(normal, towards_the_eye(position)));
    int2 beside = min(pixel + int2(4, 0), picture_size() - 1);
    float there = depth_at(beside);
    if (there > 0.0) {
        float3 towards = point_at(float2(beside), there) - position;
        if (length(towards) < occlusion_radius()) sky *= 1.0 - saturate(dot(normalize(towards), normal_at(pixel)));
    }
    return there < depth ? sky : 1.0;
}
"""
A_SHADER_READING_DEPTH_ALONE = "float ambient_occlusion(int2 pixel, float depth, float3 position, float3 normal) { return 0.5; }\n"


class AProjectsShader:
    """A Scene Render whose project holds an occlusion shader it names, with what it warned."""

    def __init__(self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch, text: "str | None" = A_SHADER) -> None:
        self.said: "list[str]" = []
        monkeypatch.setattr(scene_render_own_shader.log, "warning", lambda message, **attrs: self.said.append(message))
        monkeypatch.setattr(scene_render_own_shader.log, "info", lambda message, **attrs: None)
        monkeypatch.setattr(scene_render_own_shader, "LOOKED_AT_EVERY_SECONDS", 0.0)
        self.file = tmp_path / "project" / "occlusion.slang"
        self.file.parent.mkdir()
        if text is not None:
            self.file.write_text(text)
        self.named = ValueInput("occlusion.slang")
        self.each_frame, self.ctx, states, self.render, _ = a_scene_render(ambient_occlusion_shader=self.named)
        # The node took its context's folder when it was made, before the project was: the shader's.
        self.follow_the_folder(monkeypatch)
        states.waiting.append(SceneState(str(the_room(tmp_path))))

    def follow_the_folder(self, monkeypatch: pytest.MonkeyPatch) -> None:
        found = scene_render_own_shader.shader_file
        monkeypatch.setattr(
            scene_render_own_shader, "shader_file", lambda name, _directory: found(name, str(self.file.parent))
        )

    @property
    def asked_for(self) -> "list[Any]":
        return [
            request
            for request in self.ctx.gpu_limited_access.requested
            if request.arguments["label"] == "scene-render own ambient occlusion"
        ]

    @property
    def built_in(self) -> Any:
        return kernel_labeled(self.ctx, "scene-render-occlusion-scan")


def test_the_project_s_shader_finds_the_occlusion_once_its_kernel_is_built(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    project = AProjectsShader(tmp_path, monkeypatch)
    project.each_frame(project.ctx)
    assert len(project.built_in.draws) == 1, "the built-in shader draws while it is building"

    (request,) = project.asked_for
    own = request.build()
    project.each_frame(project.ctx)

    (draw,) = own.draws
    assert len(project.built_in.draws) == 1
    smoothed = kernel_labeled(project.ctx, "scene-render-occlusion-smoothing").draws[-1]
    assert smoothed["bindings"]["occlusion_scanned"] is draw["color_targets"][0]
    color = matte_kernel(project.ctx).draws[-1]
    assert color["bindings"][AMBIENT_OCCLUSION_BINDING] is smoothed["color_targets"][0]
    assert request.arguments["color_attachment_formats"] == [OCCLUSION_FORMAT]
    assert project.said == []

    project.named.value = ""
    project.each_frame(project.ctx)
    assert (len(own.draws), len(project.built_in.draws)) == (1, 2), "with none named the built-in one draws at once"


def test_an_edit_draws_once_built_and_one_that_does_not_compile_leaves_the_built_in(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    project = AProjectsShader(tmp_path, monkeypatch)
    project.each_frame(project.ctx)
    first = project.asked_for[0].build()
    project.each_frame(project.ctx)
    project.each_frame(project.ctx)
    assert len(project.asked_for) == 1, "a file that did not change is built once"

    project.file.write_text(A_SHADER_READING_DEPTH_ALONE)
    project.each_frame(project.ctx)
    assert len(first.draws) == 3, "the shader before the edit draws until the edit is built"
    second = project.asked_for[1].build()
    second.binding_names = [NEARNESS_BINDING]
    project.each_frame(project.ctx)
    assert set(second.draws[0]["bindings"]) == {NEARNESS_BINDING}, "a binding it does not read is left out"

    project.file.write_text("float ambient_occlusion(int2 pixel) { nonsense }\n")
    project.each_frame(project.ctx)
    refused = project.asked_for[2]
    refused.state, refused.refusal = "refused", "occlusion.slang(1): error: nonsense"
    project.each_frame(project.ctx)
    project.each_frame(project.ctx)

    assert project.said == [
        "Scene Render draws its built-in ambient occlusion: occlusion.slang does not compile: "
        "occlusion.slang(1): error: nonsense"
    ]
    assert len(project.built_in.draws) == 3

    project.file.write_text(A_SHADER)
    project.each_frame(project.ctx)
    fixed = project.asked_for[3].build()
    project.each_frame(project.ctx)
    assert len(fixed.draws) == 1, "mended, it draws without a restart"


@pytest.mark.parametrize(
    ("named", "text", "why"),
    [
        ("occlusion.slang", None, "there is no shader at"),
        ("../room.usda", A_SHADER, "is not inside the project"),
        ("occlusion.slang", "float sky() { return 1.0; }", f"holds no function `{OWN_OCCLUSION_SIGNATURE}`"),
    ],
)
def test_a_shader_that_is_not_there_or_holds_no_such_function_is_named_with_why_once(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, named: str, text: "str | None", why: str
):
    project = AProjectsShader(tmp_path, monkeypatch, text)
    project.named.value = named
    project.each_frame(project.ctx)
    project.each_frame(project.ctx)

    (said,) = project.said
    assert why in said
    assert project.asked_for == []
    assert len(project.built_in.draws) == 2
    assert len(project.render.writes) == 2


def test_a_shader_reading_a_texture_it_is_not_handed_leaves_the_built_in_and_says_which(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    project = AProjectsShader(tmp_path, monkeypatch, "Sampler2D noise;\n" + A_SHADER)
    project.each_frame(project.ctx)
    own = project.asked_for[0].build()
    own.binding_names = [NEARNESS_BINDING, "noise"]
    project.each_frame(project.ctx)
    project.each_frame(project.ctx)

    assert project.said == [
        "Scene Render draws its built-in ambient occlusion: occlusion.slang reads noise, which Scene Render does not hand it"
    ]
    assert (len(own.draws), len(project.built_in.draws)) == (0, 3)


def test_a_shader_path_whose_links_lead_in_a_circle_draws_the_built_in_until_it_is_mended(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    project = AProjectsShader(tmp_path, monkeypatch, None)
    project.file.symlink_to(project.file.name)
    project.each_frame(project.ctx)
    assert len(project.said) == 1
    assert len(project.built_in.draws) == 1

    project.file.unlink()
    project.file.write_text(A_SHADER)
    project.each_frame(project.ctx)
    own = project.asked_for[0].build()
    project.each_frame(project.ctx)
    assert len(own.draws) == 1


def compiled(text: str, folder: Path) -> "subprocess.CompletedProcess[str]":
    """slangc's word on the fragment stage Scene Render writes around `text`."""
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc compiles the shader")
    part = OwnShaderPart(
        "ambient occlusion",
        OWN_OCCLUSION_FUNCTION,
        OWN_OCCLUSION_SIGNATURE,
        OWN_OCCLUSION_BEFORE_SLANG,
        OWN_OCCLUSION_AFTER_SLANG,
        {},
        frozenset(),
    )
    (folder / "own.slang").write_text(part.fragment_of(text, "shaders/occlusion.slang"))
    return subprocess.run(
        [slangc, "own.slang", "-entry", "main", "-stage", "fragment", "-target", "spirv", "-o", "own.spv"],
        cwd=folder,
        capture_output=True,
        text=True,
    )


def test_a_shader_calling_everything_it_is_given_compiles_and_an_error_names_its_own_line(tmp_path: Path):
    whole = compiled(A_SHADER, tmp_path)
    assert whole.returncode == 0, whole.stderr

    broken = compiled(A_SHADER.replace("picture_size() - 1", "picture_width() - 1"), tmp_path)
    assert broken.returncode != 0
    assert "shaders/occlusion.slang" in broken.stderr
    assert "3" in broken.stderr.split("shaders/occlusion.slang", 1)[1][:8]
