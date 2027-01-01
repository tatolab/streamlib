# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Preview Surface's shader, as MaterialX writes it and Scene Render changes it: it compiles,
reads each texture as varying from one fragment to the next, lays the light passing through clear
glass into its coverage, dims the dome's light by the surface's occlusion and the ambient
occlusion, and skips a light that sends nothing; and the color pass draws every opaque surface
black for it to be drawn over, and no see-through one."""

from __future__ import annotations

import re
import shutil
import subprocess
from pathlib import Path

import pytest

from tatolab.scene.preview_surface_materialx import TextureFed, generated_preview_surface_shader
from tatolab.scene.scene_render_materialx import BINDINGS
from tatolab.scene.scene_render_shaders import FLAG_WHAT_IS_LAID_OVER, SCENE_RENDER_COLOR_FRAGMENT_SLANG
from tatolab.scene.scene_render_surface_shaders import preview_surface_fragment

#: A surface reading four textures, its opacity one of them, laid over what is behind it.
TEXTURED = (TextureFed("diffuseColor", "rgb", True), TextureFed("normal", "rgb", False), TextureFed("opacity", "a", True), TextureFed("roughness", "g", False))


def compiled(fragment: str, tmp_path: Path) -> Path:
    """`fragment` compiled to SPIR-V by slangc."""
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc is not on PATH to compile the fragment with")
    (tmp_path / "fragment.slang").write_text(fragment)
    run = subprocess.run(
        [slangc, "fragment.slang", "-entry", "main", "-stage", "fragment", "-target", "spirv", "-o", "fragment.spv"],
        cwd=tmp_path,
        capture_output=True,
        text=True,
    )
    assert run.returncode == 0, run.stderr
    return tmp_path / "fragment.spv"


@pytest.mark.parametrize("shape, see_through", [(TEXTURED, False), (TEXTURED, True), ((), False)])
def test_the_fragment_compiles(shape, see_through, tmp_path: Path):
    compiled(preview_surface_fragment(generated_preview_surface_shader(shape, see_through), BINDINGS), tmp_path)


def test_the_color_pass_fragment_compiles(tmp_path: Path):
    compiled(SCENE_RENDER_COLOR_FRAGMENT_SLANG, tmp_path)


def test_each_texture_is_read_as_varying_from_one_fragment_to_the_next(tmp_path: Path):
    fragment = preview_surface_fragment(generated_preview_surface_shader(TEXTURED, False), BINDINGS)

    for name in ("diffuseColor", "normal", "opacity", "roughness"):
        assert f"#define {name}_texture_file images[NonUniformResourceIndex({name}_texture_file_image)]" in fragment
    spirv_dis = shutil.which("spirv-dis")
    if spirv_dis is None:
        pytest.skip("spirv-dis is not on PATH to read the SPIR-V with")
    listing = subprocess.run([spirv_dis, str(compiled(fragment, tmp_path))], capture_output=True, text=True, check=True).stdout
    images = re.search(r"OpName (%\w+) \"images\"", listing)
    assert images is not None
    reads = re.findall(rf"(%\w+) = OpAccessChain %\w+ {images.group(1)} ", listing)
    assert len(reads) >= 4, "one read of the images for each texture"
    decorated = set(re.findall(r"OpDecorate (%\w+) NonUniform", listing))
    assert all(read in decorated for read in reads), "every read of the images is marked NonUniform"


def test_clear_glass_lays_the_light_passing_through_it_into_its_coverage():
    source = generated_preview_surface_shader(TEXTURED, True).pixel_source

    transmission = source[source.index("float3 mx_surface_transmission(") :]
    body = transmission[transmission.index("{") + 1 : transmission.index("}")]
    assert body.strip() == "return tint;", "the transmission reads no light, as MaterialX's opacity method has it"
    passing = source[source.index("// Calculate the BSDF transmission for viewing direction") :]
    assert re.search(r"\w+\.transparency \+= \w+\.response;", passing), "what it lets through is its transparency"
    assert not re.search(r"\w+\.color \+= \w+\.response;", passing[: passing.index("// Compute and apply surface opacity")])


def test_the_dome_s_scattered_light_is_dimmed_by_the_sky_the_surface_sees_and_not_its_whole_environment():
    source = generated_preview_surface_shader(TEXTURED, False).pixel_source

    assert "u_ambOccMap" not in source, "no occlusion map of MaterialX's own is read"
    assert "float displacement, float surface_occlusion_input, out surfaceshader out1)" in source
    assert re.search(r"sky_visible = lerp\(1\.0, saturate\(surface_occlusion_input\) \* ambient_occlusion_reaching\(", source)
    environment = source[source.index("// Add environment contribution") :]
    assert "occlusion * coat_bsdf_out.response" in environment and "        occlusion = 1.0;" in source, (
        "the environment's light as a whole is not dimmed by the occlusion"
    )
    irradiance = function_named(preview_surface_fragment(generated_preview_surface_shader(TEXTURED, False), BINDINGS), "float3 mx_environment_irradiance(")
    assert "domes_scattered(environment_irradiance, N, min(sky_visible, scene_bounced_light.a))" in irradiance


#: The reflected light of a Preview Surface's fragment, its own `mx_environment_radiance` lines
#: evaluated on the CPU: a dome sending 1 from every direction, the split sum's scale 1, and the
#: scene's reflected light and share and the sky the surface sees given for each case, the last
#: case's reflection too rough to show the scene.
REFLECTED_HARNESS = """
struct FresnelData { bool refraction; };
struct WhiteCube { float4 SampleLevel(float3 direction, float level) { return float4(1.0, 1.0, 1.0, 1.0); } };
static WhiteCube environment_specular;
float3 dome_reflection_reaching(WhiteCube dome, float3 direction, float level, float occlusion) {
    return dome.SampleLevel(direction, level).rgb * occlusion;
}
float3 domes_reflected(WhiteCube dome, float3 way, float level, float occlusion) {
    return dome_reflection_reaching(dome, way, level, occlusion);
}
static float sky_visible;
static float4 scene_reflection;
static const float3 scene_glow_shine = float3(0.0, 0.0, 0.0);
THE_FUNCTIONS
float3 reflected(float NdotV, float avgAlpha) {
    FresnelData fd;
    fd.refraction = false;
    float3 L = float3(0.0, 0.0, 1.0);
    float3 FG = float3(1.0, 1.0, 1.0);
    float u_envLightIntensity = 1.0;
    float3 from_the_faces = float3(0.0, 0.0, 0.0);
THE_LINES
}
RWStructuredBuffer<float4> cases;
RWStructuredBuffer<float> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    for (int at = 0; at < THE_COUNT; at++) {
        float4 one = cases[at];
        sky_visible = one.x;
        scene_reflection = float4(one.y, one.y, one.y, one.z);
        results[at] = reflected(0.9, at == THE_COUNT - 1 ? 0.25 : 0.04).x;
    }
}
"""

REFLECTED_MAIN = """
#include <cstdio>
int main() {
    float given[] = { THE_CASES };
    Vector<float, 4> cases[THE_COUNT];
    float results[THE_COUNT];
    for (int at = 0; at < THE_COUNT; at++) cases[at] = Vector<float, 4>(given[3 * at], given[3 * at + 1], given[3 * at + 2], 0.0f);
    GlobalParams_0 globals;
    globals.cases_0.data = cases;
    globals.cases_0.count = THE_COUNT;
    globals.results_0.data = results;
    globals.results_0.count = THE_COUNT;
    _evaluate(nullptr, nullptr, &globals);
    for (int at = 0; at < THE_COUNT; at++) std::printf("%g\\n", results[at]);
    return 0;
}
"""


def function_named(source: str, signature: str) -> str:
    start = source.index(signature)
    return source[start : source.index("\n}\n", start) + 3]


def test_the_dome_s_reflected_light_is_dimmed_by_the_specular_occlusion_and_the_scene_s_own_is_left_whole(tmp_path: Path):
    slangc = shutil.which("slangc")
    compiler = shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler evaluate the reflected light on the CPU")
    fragment = preview_surface_fragment(generated_preview_surface_shader(TEXTURED, False), BINDINGS)
    radiance = function_named(fragment, "float3 mx_environment_radiance(")
    lines = "\n".join(line for line in radiance.splitlines() if line.startswith(("    float3 Li =", "    return Li")))
    functions = function_named(fragment, "float specular_occlusion(") + function_named(fragment, "float3 scene_reflected_over(")
    functions = function_named(fragment, "float share_shown_by(") + functions
    # (sky visible, the scene's reflected light, its share): wholly the scene's, wholly the dome's,
    # and half of each, under a sky a fifth seen; then the dome's under a whole sky, and in a rough
    # surface under a smooth coat, whose reflections were traced.
    cases = [(0.2, 0.7, 1.0), (0.2, 0.7, 0.0), (0.2, 0.7, 0.5), (1.0, 0.7, 0.0), (1.0, 0.7, 1.0)]
    count = str(len(cases))
    (tmp_path / "reflected.slang").write_text(
        REFLECTED_HARNESS.replace("THE_FUNCTIONS", functions).replace("THE_LINES", lines).replace("THE_COUNT", count)
    )
    translated = subprocess.run(
        [slangc, "reflected.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "reflected.cpp"],
        cwd=tmp_path,
        capture_output=True,
        text=True,
    )
    assert translated.returncode == 0, translated.stderr
    cpp = tmp_path / "reflected.cpp"
    numbers = ", ".join(f"{number}f" for case in cases for number in case)
    cpp.write_text(cpp.read_text() + REFLECTED_MAIN.replace("THE_CASES", numbers).replace("THE_COUNT", count))
    built = subprocess.run([compiler, "-std=c++17", "-w", "-o", "reflected", "reflected.cpp"], cwd=tmp_path, capture_output=True, text=True)
    assert built.returncode == 0, built.stderr[-4000:]
    scene_s, dome_s, half, open_sky, under_a_coat = (
        float(value) for value in subprocess.run([str(tmp_path / "reflected")], capture_output=True, text=True, check=True).stdout.split()
    )

    assert scene_s == pytest.approx(0.7, abs=1e-5), "the light the scene's reflections traced is not dimmed by the occlusion"
    assert 0.2 <= dome_s < 0.5, "the dome's reflected light is dimmed by the specular occlusion, never more than the sky"
    assert half == pytest.approx(0.5 * dome_s + 0.5 * 0.7, abs=1e-5)
    assert open_sky == pytest.approx(1.0, abs=1e-5), "a surface that sees its whole sky reflects the whole dome"
    assert under_a_coat == pytest.approx(1.0, abs=1e-5), "what the coat reflects is not the rough surface's"


def test_a_light_that_sends_nothing_is_skipped_before_the_surface_is_lit_by_it():
    fragment = preview_surface_fragment(generated_preview_surface_shader((), False), BINDINGS)

    called = fragment.index("light_reaching(activeLightIndex,")
    skipped = fragment.index("if (all(lightShader.intensity <= 0.0)) continue;", called)
    lit = fragment.index("makeClosureData(CLOSURE_TYPE_REFLECTION", called)
    assert skipped < lit, "the skip comes before the light's BSDFs are evaluated"


#: `of_an_opaque_surface` evaluated on the CPU over records of three materials: 0 an opaque surface,
#: 1 a see-through one, 2 one cut out by its opacity; and of a camera card's mask, a card numbered 1
#: at its soft edge and one numbered 2 within it.
PARTS_HARNESS = """
struct VertexToFragment { int card; int material; uint kind; float2 texture_coordinates; };
struct View { uint flags; };
static View view;
static bool dropped;
static const uint TEXELS_PER_MATERIAL = 2u;
static const int FRAGMENTS = 8;
static const uint GRID_KIND_BACKGROUND = 1u;
static const float4 RECORDS[6] = {
    float4(0.0, 0.0, 0.0, 0.0), float4(1.0, 1.0, 1.0, 0.0),
    float4(0.0, 0.0, 0.0, 0.0), float4(0.3, 0.3, 0.3, 0.0),
    float4(0.5, 0.0, 0.0, 0.0), float4(1.0, 1.0, 1.0, 1.0),
};
static const int records = 0;
float4 texel_of(int data, uint index) { return RECORDS[index]; }
uint material_record(int material) { return uint(material) * TEXELS_PER_MATERIAL; }
uint input_texel(uint record, uint input) { return record + input; }
float2 card_st(float2 st) { return st; }
float card_mask(uint slot, float2 st) { return slot == 1u ? 0.5 : 1.0; }
float card_coverage(float mask) { return mask; }
THE_PARTS
RWStructuredBuffer<float4> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    // card, material and kind, for each part of the color pass.
    int3 fragments[FRAGMENTS] = {
        int3(0, 0, 0), int3(0, 1, 0), int3(0, 2, 0), int3(0, -1, 0),
        int3(1, -1, 0), int3(2, -1, 0), int3(1, -1, 1), int3(0, -1, 2),
    };
    uint settings[2] = { 0u, THE_LAID_OVER };
    for (int setting = 0; setting < 2; setting++) {
        view.flags = settings[setting];
        for (int at = 0; at < FRAGMENTS; at++) {
            VertexToFragment fragment;
            fragment.card = fragments[at].x;
            fragment.material = fragments[at].y;
            fragment.kind = uint(fragments[at].z);
            fragment.texture_coordinates = float2(0.5, 0.5);
            dropped = false;
            bool black = of_an_opaque_surface(fragment);
            results[setting * FRAGMENTS + at] = float4(dropped ? 1.0 : 0.0, black ? 1.0 : 0.0, 0.0, 0.0);
        }
    }
}
"""

PARTS_MAIN = """
#include <cstdio>
int main() {
    Vector<float, 4> written[16];
    GlobalParams_0 globals;
    globals.results_0.data = written;
    globals.results_0.count = 16;
    _evaluate(nullptr, nullptr, &globals);
    for (int index = 0; index < 16; index++) std::printf("%g %g\\n", written[index].x, written[index].y);
    return 0;
}
"""


def test_the_color_pass_draws_opaque_surfaces_black_and_each_card_in_the_part_it_belongs_to(tmp_path: Path):
    slangc = shutil.which("slangc")
    compiler = shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler evaluate the parts on the CPU")
    parts = f"static const uint FLAG_WHAT_IS_LAID_OVER = {FLAG_WHAT_IS_LAID_OVER}u;\n" + "".join(
        function_named(SCENE_RENDER_COLOR_FRAGMENT_SLANG, f"bool {name}(")
        for name in ("blends_over_what_is_behind", "of_an_opaque_surface")
    )
    source = PARTS_HARNESS.replace("THE_PARTS", parts.replace("discard;", "{ dropped = true; return false; }"))
    (tmp_path / "parts.slang").write_text(source.replace("THE_LAID_OVER", f"{FLAG_WHAT_IS_LAID_OVER}u"))
    translated = subprocess.run(
        [slangc, "parts.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "parts.cpp"],
        cwd=tmp_path,
        capture_output=True,
        text=True,
    )
    assert translated.returncode == 0, translated.stderr
    cpp = tmp_path / "parts.cpp"
    cpp.write_text(cpp.read_text() + PARTS_MAIN)
    built = subprocess.run([compiler, "-std=c++17", "-w", "-o", "parts", "parts.cpp"], cwd=tmp_path, capture_output=True, text=True)
    assert built.returncode == 0, built.stderr[-4000:]
    rows = subprocess.run([str(tmp_path / "parts")], capture_output=True, text=True, check=True).stdout.split("\n")
    # (dropped, drawn black) for: an opaque surface, a see-through one, one cut out by its opacity, a
    # mesh bound to no material, a camera card's soft edge, one within its edge, a camera background
    # and a head occluder.
    got = [tuple(int(float(value)) for value in row.split()) for row in rows if row]
    assert got[:8] == [(0, 1), (1, 0), (0, 1), (0, 1), (1, 0), (0, 0), (0, 0), (0, 0)], (
        "its first part: every opaque surface black at its depth, and all that hides what is behind it"
    )
    assert got[8:] == [(1, 0)] * 4 + [(0, 0)] + [(1, 0)] * 3, "its second part: the card's edge alone"
