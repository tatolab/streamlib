# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""How much of a surface's light it mirrors, as its MaterialX shader says it: evaluated on the CPU, seen
straight on with light of 1 from all around and no lamps. It is written only while it is asked for."""

from __future__ import annotations

import re
import shutil
import subprocess
from pathlib import Path
from typing import Any

import pytest

from materialx_stand_ins import StandInGpu, StandInTextures, a_scene_render_s_materials, drawn_by, passes_until, ready_passes
from tatolab.scene import scene_render_materialx
from tatolab.scene.materialx_shaders import MaterialXShaderNotGenerated, telling_what_it_mirrors
from tatolab.scene.scene_render_area_lights_reaching import AREA_LIGHTS_TOLD_SLANG
from tatolab.scene.scene_render_materialx import BINDINGS
from tatolab.scene.scene_render_surface_shaders import (
    MaterialXDocument,
    SurfaceKind,
    SurfaceShape,
    generated_shader,
    surface_fragment,
)
from test_materialx_shaders import the_parquet

GRAY = (0.5, 0.5, 0.5)
#: About what of light straight on a smooth surface that is not metal reflects.
NOT_METAL = 0.042
#: The names each surface node has for its color, how metal it is and its roughness.
DOCUMENT_INPUTS = {
    "open_pbr_surface": ("base_color", "base_metalness", "specular_roughness"),
    "gltf_pbr": ("base_color", "metallic", "roughness"),
    "standard_surface": ("base_color", "metalness", "specular_roughness"),
    "disney_principled": ("baseColor", "metallic", "roughness"),
}


def with_body(source: str, signature: str, body: str) -> str:
    """`source` with the body of the function starting with `signature` made `body`."""
    opened = source.index("{", source.index(signature))
    depth, at = 1, opened + 1
    while depth:
        depth += {"{": 1, "}": -1}.get(source[at], 0)
        at += 1
    return f"{source[:opened]}{{ {body} }}{source[at:]}"


def literal(value: Any) -> str:
    if value is None or isinstance(value, (bool, int, float)):
        return str(value or 0).lower()
    numbers = ", ".join(repr(float(number)) for number in value)
    return f"float{len(value)}({numbers})" if len(value) < 5 else "float4x4(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1)"


def light_and_mirrored_share(
    kind: SurfaceKind, given: "dict[str, Any]", scratch: Path, reflected: float = 1.0, eye: "tuple[float, float, float]" = (0.0, 0.0, 3.0)
) -> "tuple[float, float]":
    """The light the shader of `kind` sends an `eye` with the values `given`, and the share it says is mirrored,
    where what it reflects is as bright as `reflected`."""
    slangc, compiler = shutil.which("slangc"), shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler evaluate the surface on the CPU")
    shader = generated_shader(kind)
    values = {member.name: member.value for member in shader.uniforms.members}
    assert set(given) <= set(values)
    values = {**values, "u_envLightIntensity": 1.0, "u_viewPosition": eye, **given}
    # What it prints for the runtime is left out: the processor's own `printf` would mix it with the result.
    source = surface_fragment(kind, shader, BINDINGS).replace(AREA_LIGHTS_TOLD_SLANG, "")
    source = re.sub(
        r"#define (\w+) pixel_values\[drawn_slot\]\.\w+", lambda read: f"#define {read[1]} {literal(values.get(read[1]))}", source
    )
    source = with_body(
        source,
        "float3 mx_environment_radiance(",
        "N = mx_forward_facing_normal(N, V); last_reflects = mx_ggx_dir_albedo(clamp(dot(N, V), M_FLOAT_EPS, 1.0), "
        f"mx_average_alpha(alpha), fd); return last_reflects * {reflected!r};",
    )
    source = with_body(source, "float3 mx_environment_irradiance(", "return float3(1.0);")
    source = with_body(source, "int numActiveLightSources()", "return 0;")
    source = with_body(source, "void light_reaching(", "result.intensity = float3(0.0); result.direction = float3(0, 0, 1);")
    # What the processor has no instruction for, read by none of what is evaluated.
    source = re.sub(r"(\w+)\.Gather\((?:[^()]|\([^()]*\))*\)", "float4(1.0)", source).replace("fwidth(", "(0.01 + 0 * ")
    source = re.sub(r"sky_visible = [^;]*\([^;]*;", "sky_visible = 1.0;", source)
    entry_at = source.index("float4 light_drawn(")
    entry = source[entry_at : source.index("    return float4(min(", entry_at)]
    entry = entry[entry.index("    // Fragment shader inputs") :]
    bitangent = "_vd.bitangentWorld = float3(0, 1, 0);" if re.search(r"bitangentWorld\s*:", source) else ""
    (scratch / "surface.slang").write_text(
        f"""{source[:entry_at]}
RWStructuredBuffer<float2> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {{
    VertexData _vd = {{}};
    _vd.normalWorld = float3(0, 0, 1);
    _vd.tangentWorld = float3(1, 0, 0);
    {bitangent}
    drawn_slot = 0;
{entry}
    results[0] = float2(out1.r, mirrored_share);
}}
"""
    )
    command = [slangc, "surface.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "surface.cpp"]
    translated = subprocess.run(command, cwd=scratch, capture_output=True, text=True)
    assert translated.returncode == 0, translated.stderr[-4000:]
    cpp = (scratch / "surface.cpp").read_text()
    block, results = re.findall(r"struct (GlobalParams_\w+)", cpp)[0], re.findall(r"\bresults_\w+", cpp)[0]
    (scratch / "surface.cpp").write_text(
        f"""{cpp}
#include <cstdio>
int main() {{
    float result[2] = {{}};
    static {block} globals;
    globals.{results}.data = (decltype(globals.{results}.data))result;
    globals.{results}.count = 1;
    _evaluate(nullptr, nullptr, &globals);
    std::printf("%.7g %.7g\\n", result[0], result[1]);
    return 0;
}}
"""
    )
    built = subprocess.run([compiler, "-std=c++17", "-w", "-o", "surface", "surface.cpp"], cwd=scratch, capture_output=True, text=True)
    assert built.returncode == 0, built.stderr[-4000:]
    light, share = subprocess.run([str(scratch / "surface")], capture_output=True, text=True, check=True).stdout.split()
    return float(light), float(share)


def of_the_drawing(model: str, **inputs: Any) -> "tuple[SurfaceKind, dict[str, Any]]":
    """The kind of a surface the drawing holds itself, drawn through `model`, and its values."""
    return SurfaceKind(SurfaceShape((), model, False), False, True), {f"usd_preview_surface_{name}": value for name, value in inputs.items()}


@pytest.mark.parametrize("model", ["UsdPreviewSurface", "gltf_pbr"])
def test_a_surface_mirrors_more_of_its_light_the_more_metal_it_is(tmp_path: Path, model: str):
    color, normal = ("diffuseColor", {"normal": (0.0, 0.0, 1.0)}) if model == "UsdPreviewSurface" else ("base_color", {})

    def share(metallic: float) -> float:
        kind, values = of_the_drawing(model, **{color: GRAY}, metallic=metallic, roughness=0.1, **normal)
        light, share = light_and_mirrored_share(kind, values, tmp_path)
        if metallic == 0.0:
            assert light * share == pytest.approx(NOT_METAL, abs=0.002)
        return share

    # One step of noise in a map of it does not make a mirror of it.
    plastic, noisy, half, metal = (share(metallic) for metallic in (0.0, 0.004, 0.5, 1.0))
    assert plastic == pytest.approx(0.08, abs=0.01) and noisy == pytest.approx(plastic, abs=0.02)
    assert noisy < half < metal and metal == pytest.approx(1.0, abs=1e-3)


@pytest.mark.parametrize("surface", DOCUMENT_INPUTS)
@pytest.mark.parametrize(("metal", "expected"), [(0.0, 0.08), (1.0, 1.0)])
def test_a_document_s_surface_mirrors_as_much_as_it_is_metal(tmp_path: Path, surface: str, metal: float, expected: float):
    color, metalness, roughness = DOCUMENT_INPUTS[surface]
    document = tmp_path / "surface.mtlx"
    document.write_text(
        f"""<?xml version="1.0"?>
<materialx version="1.39" colorspace="lin_rec709">
  <{surface} name="S" type="surfaceshader">
    <input name="{color}" type="color3" value="0.5, 0.5, 0.5"/>
    <input name="{metalness}" type="float" value="{metal}"/>
    <input name="{roughness}" type="float" value="0.1"/>
  </{surface}>
  <surfacematerial name="M" type="material"><input name="surfaceshader" type="surfaceshader" nodename="S"/></surfacematerial>
</materialx>
"""
    )
    _, share = light_and_mirrored_share(SurfaceKind(MaterialXDocument(str(document), "M"), False, True), {}, tmp_path)
    assert share == pytest.approx(expected, abs=0.02)


def test_a_wet_coat_mirrors_over_a_rough_surface_which_mirrors_nothing_itself(tmp_path: Path):
    rough = {"base_color": (0.02, 0.02, 0.02), "metallic": 0.0, "roughness": 0.9}
    _, dry = light_and_mirrored_share(*of_the_drawing("gltf_pbr", **rough), tmp_path)
    _, wet = light_and_mirrored_share(*of_the_drawing("gltf_pbr", **rough, clearcoat=1.0, clearcoat_roughness=0.05), tmp_path)
    assert dry == 0.0 and wet > 0.3


def test_a_puddle_mirrors_as_much_where_what_it_shows_is_dark_as_where_it_is_bright(tmp_path: Path):
    """Dark asphalt under water, seen from a little above it, by a wall in the dark and by a lit sign."""
    asphalt = {"base_color": (0.06, 0.06, 0.06), "metallic": 0.0, "roughness": 0.6}
    puddle, values = of_the_drawing("gltf_pbr", **asphalt, clearcoat=1.0, clearcoat_roughness=0.02)
    dark, lit = (light_and_mirrored_share(puddle, values, tmp_path, each, eye=(2.9, 0.0, 0.85))[1] for each in (0.05, 10.0))
    assert 0.6 < dark < lit


@pytest.mark.parametrize("glow", [0.5, 10.0])
def test_a_dark_smooth_tube_that_glows_is_no_mirror(tmp_path: Path, glow: float):
    tube, values = of_the_drawing(
        "gltf_pbr", base_color=(0.0, 0.0, 0.0), metallic=0.0, roughness=0.1, emissive=(glow,) * 3, emissive_strength=1.0
    )
    light, share = light_and_mirrored_share(tube, values, tmp_path)
    assert light > glow and share < 0.1
    # Switched off, it is seen by what it mirrors alone.
    _, off = light_and_mirrored_share(tube, {**values, **{name: (0.0,) * 3 for name in values if name.endswith("emissive")}}, tmp_path)
    assert off == pytest.approx(1.0, abs=1e-3)


def test_the_neon_street_s_own_tubes_are_no_mirrors(tmp_path: Path):
    hero = Path(__file__).parents[3] / "examples/neon-street/scenes/materials/NeonHero.mtlx"
    light, share = light_and_mirrored_share(SurfaceKind(MaterialXDocument(str(hero), "look"), False, True), {}, tmp_path)
    assert light > 1.0 and share < 0.1


def test_a_bright_lamp_in_a_surface_mirroring_little_counts_by_its_light(tmp_path: Path):
    plastic, values = of_the_drawing("gltf_pbr", base_color=GRAY, metallic=0.0, roughness=0.1)
    _, lamp = light_and_mirrored_share(plastic, values, tmp_path, reflected=10.0)
    assert lamp > 0.4


def test_a_lobe_written_otherwise_is_refused_rather_than_taken_for_one_that_mirrors_nothing():
    closure = "struct BSDF { float3 response; float3 throughput; };\n"
    lobe = "        float3 Li = mx_environment_radiance(N, V, X, safeAlpha, distribution, fd);\n        bsdf.response = Li * comp;\n"
    given = "    shaded.color += occlusion * out.response;\n    return Li * FG * u_envLightIntensity;\n"
    assert "mirrored_light += occlusion * out.mirrored;" in telling_what_it_mirrors(closure + lobe + given)
    with pytest.raises(MaterialXShaderNotGenerated):
        telling_what_it_mirrors(closure + lobe.replace("Li * comp", "comp * Li") + given)
    with pytest.raises(MaterialXShaderNotGenerated):
        telling_what_it_mirrors(closure + lobe + given + "ClosureData closureData = makeClosureData(CLOSURE_TYPE_EMISSION, L);")
    with pytest.raises(MaterialXShaderNotGenerated):
        telling_what_it_mirrors(closure + lobe + given.replace("Li * FG", "FG * Li"))


def test_a_surface_writes_its_share_only_while_asked_to_and_is_drawn_as_before_until_the_kernel_writing_it_is_built(tmp_path: Path):
    gpu, textures = StandInGpu(), StandInTextures(the_parquet(tmp_path))
    materials = a_scene_render_s_materials(gpu)
    assert [each.arguments["color_targets"] for each in ready_passes(materials, gpu, textures)] == [["hdr"]]
    (alone,) = gpu.requests
    assert "static float mirrored_share" not in alone.arguments["fragment_source"]

    materials.surfaces.tell_what_they_mirror = True
    (waiting,) = drawn_by(materials, gpu, textures)
    telling = gpu.requests[-1]
    assert len(gpu.requests) == 2 and waiting.kernel is alone.built, "never matte for it"
    assert len(telling.arguments["color_attachment_formats"]) == 2
    assert telling.arguments["label"] != alone.arguments["label"]
    telling.state = "ready"
    (told,) = drawn_by(materials, gpu, textures)
    assert told.kernel is telling.built and told.arguments["color_targets"] == ["hdr", "shown"]

    materials.surfaces.tell_what_they_mirror = False
    (again,) = drawn_by(materials, gpu, textures)
    assert again.kernel is alone.built and again.arguments["color_targets"] == ["hdr"]
    assert len(gpu.requests) == 2


def test_a_surface_first_drawn_while_asked_to_is_asked_for_that_way_alone(tmp_path: Path):
    gpu, textures = StandInGpu(), StandInTextures(the_parquet(tmp_path))
    materials = a_scene_render_s_materials(gpu)
    materials.surfaces.tell_what_they_mirror = True
    (drawn,) = ready_passes(materials, gpu, textures)
    assert len(gpu.requests) == 1 and drawn.arguments["color_targets"] == ["hdr", "shown"]


def test_a_surface_that_cannot_write_its_share_is_drawn_without_it_and_named_once(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    warnings: "list[str]" = []
    monkeypatch.setattr(scene_render_materialx.log, "warning", lambda message, **_: warnings.append(message))
    gpu, textures = StandInGpu(), StandInTextures(the_parquet(tmp_path))
    materials = a_scene_render_s_materials(gpu)
    materials.surfaces.tell_what_they_mirror = True
    passes_until(materials, gpu, textures, lambda drawn: bool(gpu.requests))
    gpu.requests[0].state, gpu.requests[0].refusal = "refused", "slangc said no"
    (drawn,) = ready_passes(materials, gpu, textures)
    assert drawn.kernel is gpu.requests[1].built and drawn.arguments["color_targets"] == ["hdr"]
    drawn_by(materials, gpu, textures)
    assert warnings == [
        "Scene Render draws the MaterialX material parquet of parquet.mtlx without telling what they mirror: slangc said no"
    ]


def test_a_surface_whose_second_kernel_writing_its_share_is_refused_is_drawn_without_it_again(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    monkeypatch.setattr(scene_render_materialx.log, "warning", lambda message, **_: None)
    gpu, textures = StandInGpu(), StandInTextures(the_parquet(tmp_path))
    materials = a_scene_render_s_materials(gpu)
    ready_passes(materials, gpu, textures)
    materials.surfaces.tell_what_they_mirror = True
    ready_passes(materials, gpu, textures)
    (told,) = drawn_by(materials, gpu, textures)
    assert told.arguments["color_targets"] == ["hdr", "shown"]
    (telling,) = set(materials.surfaces.kinds.values())
    assert not materials.surfaces.kernel_ready(gpu, telling, 1)
    gpu.requests[-1].state, gpu.requests[-1].refusal = "refused", "no"
    assert not materials.surfaces.kernel_ready(gpu, telling, 1)
    (drawn,) = drawn_by(materials, gpu, textures)
    assert drawn.kernel is gpu.requests[0].built and drawn.arguments["color_targets"] == ["hdr"]
