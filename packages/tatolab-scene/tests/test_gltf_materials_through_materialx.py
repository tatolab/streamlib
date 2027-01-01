# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A glTF file's materials drawn through MaterialX's own `gltf_pbr`: every factor, texture and
extension reaches the node's input of that name, what transmits light draws as glass, bent only
where it bounds a volume, and what blends or cuts by its alpha does so; each texture is read at the
set of coordinates it names, placed as its transform says; and each shader compiles."""

from __future__ import annotations

import base64
import json
import shutil
import struct
import subprocess
from pathlib import Path
from typing import Any

import pytest

from tatolab.scene import _native
from tatolab.scene.preview_surface_materialx import SURFACE, generated_preview_surface_shader, shape_of, values_of
from tatolab.scene.scene_render_far_sides import is_a_tinted_shell
from tatolab.scene.scene_render_glass import BEHIND_THE_GLASS_BINDING, hides_its_depth
from tatolab.scene.scene_render_materialx import BINDINGS
from tatolab.scene.scene_render_shaders import (
    SCENE_RENDER_COLOR_FRAGMENT_SLANG,
    SCENE_RENDER_DEPTH_FRAGMENT_SLANG,
    SCENE_RENDER_PICK_FRAGMENT_SLANG,
)
from tatolab.scene.scene_render_surface_shaders import SurfaceKind, generated_shader, surface_fragment

#: A white pixel.
PNG = base64.b64decode(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8/5+hHgAHggJ/PchI7wAAAABJRU5ErkJggg=="
)

MATERIALS: "dict[str, dict[str, Any]]" = {
    "Plain": {"pbrMetallicRoughness": {"baseColorFactor": [0.1, 0.2, 0.3, 1.0], "metallicFactor": 0.25, "roughnessFactor": 0.5}},
    "Coated": {
        "normalTexture": {"index": 0, "scale": 0.5},
        "emissiveFactor": [1.0, 0.5, 0.25],
        "extensions": {
            "KHR_materials_clearcoat": {
                "clearcoatFactor": 0.8,
                "clearcoatRoughnessFactor": 0.1,
                "clearcoatRoughnessTexture": {"index": 0},
                "clearcoatNormalTexture": {"index": 0, "scale": 2.0},
            },
            "KHR_materials_ior": {"ior": 1.33},
            "KHR_materials_specular": {
                "specularFactor": 0.6,
                "specularTexture": {"index": 0},
                "specularColorFactor": [0.9, 0.6, 0.2],
            },
            "KHR_materials_emissive_strength": {"emissiveStrength": 4.0},
        },
    },
    "Cloth": {
        "extensions": {
            "KHR_materials_sheen": {
                "sheenColorFactor": [0.75, 0.5, 0.25],
                "sheenRoughnessFactor": 0.5,
                "sheenRoughnessTexture": {"index": 0},
            }
        }
    },
    "Sheet": {"extensions": {"KHR_materials_transmission": {"transmissionFactor": 0.75}}},
    "Volume": {
        "alphaMode": "MASK",
        "alphaCutoff": 0.4,
        "pbrMetallicRoughness": {"baseColorFactor": [1.0, 1.0, 1.0, 0.9]},
        "extensions": {
            "KHR_materials_transmission": {"transmissionFactor": 0.5, "transmissionTexture": {"index": 0}},
            "KHR_materials_volume": {"thicknessFactor": 0.2},
        },
    },
    "Blended": {"alphaMode": "BLEND", "pbrMetallicRoughness": {"baseColorFactor": [1.0, 1.0, 1.0, 0.25]}},
    "Cut": {"alphaMode": "MASK", "alphaCutoff": 0.6, "pbrMetallicRoughness": {"baseColorTexture": {"index": 0}}},
    "Lens": {
        "alphaMode": "MASK",
        "alphaCutoff": 0.6,
        "pbrMetallicRoughness": {"baseColorTexture": {"index": 0, "extensions": {"KHR_texture_transform": {"scale": [2.0, 4.0]}}}},
        "extensions": {
            "KHR_materials_transmission": {"transmissionFactor": 1.0},
            "KHR_materials_volume": {"thicknessFactor": 0.5, "thicknessTexture": {"index": 0, "texCoord": 1}},
        },
    },
}


def a_gltf_file(folder: Path, materials: "dict[str, dict[str, Any]]") -> Path:
    """A .gltf of one triangle for each of `materials`, whose two sets of texture coordinates are
    alike, each texture the one white pixel."""
    (folder / "white.png").write_bytes(PNG)
    triangle = struct.pack("<9f6f", 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 1)
    vertex = {"POSITION": 0, "TEXCOORD_0": 1, "TEXCOORD_1": 1}
    path = folder / "materials.gltf"
    path.write_text(
        json.dumps(
            {
                "asset": {"version": "2.0"},
                "extensionsUsed": ["KHR_materials_clearcoat"],
                "scene": 0,
                "scenes": [{"nodes": list(range(len(materials)))}],
                "nodes": [{"name": name, "mesh": at} for at, name in enumerate(materials)],
                "meshes": [{"primitives": [{"attributes": vertex, "material": at}]} for at in range(len(materials))],
                "materials": [{"name": name, **material} for name, material in materials.items()],
                "textures": [{"source": 0}],
                "images": [{"uri": "white.png"}],
                "accessors": [
                    {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [1, 1, 0]},
                    {"bufferView": 0, "byteOffset": 36, "componentType": 5126, "count": 3, "type": "VEC2"},
                ],
                "bufferViews": [{"buffer": 0, "byteLength": len(triangle)}],
                "buffers": [
                    {
                        "byteLength": len(triangle),
                        "uri": "data:application/octet-stream;base64," + base64.b64encode(triangle).decode(),
                    }
                ],
            }
        )
    )
    return path


@pytest.fixture
def rows(tmp_path: Path) -> "dict[str, dict[str, Any]]":
    """Each of `MATERIALS` as the drawing hands it on."""
    stage = _native.SceneStage(str(a_gltf_file(tmp_path, MATERIALS)), "", str(tmp_path / "scratch"))
    handed_on = {row["path"].rsplit("_", 1)[-1]: row for row in stage.drawing_textures().preview_surface_materials}
    return {name: handed_on[str(at)] for at, name in enumerate(MATERIALS)}


def drawn_with(row: "dict[str, Any]") -> "dict[str, tuple[float, ...]]":
    """What `row`'s shader holds for each input of its surface node."""
    shader = generated_preview_surface_shader(shape_of(row).textures, bool(row["see_through"]), "gltf_pbr")
    packed = shader.uniforms.packed(values_of(shader, row))
    held = {}
    for member in shader.uniforms.members:
        if member.name.startswith(f"{SURFACE}_"):
            count, kind = {"float": (1, "f"), "integer": (1, "i"), "color3": (3, "f")}[member.type_name]
            held[member.name[len(SURFACE) + 1 :]] = struct.unpack_from(f"<{count}{kind}", packed, member.offset)
    return held


def test_each_factor_reaches_the_input_of_its_name(rows):
    plain = rows["Plain"]

    held = drawn_with(plain)

    assert plain["model"] == "gltf_pbr" and plain["opaque"] and not plain["glass"]
    assert held["base_color"] == pytest.approx((0.1, 0.2, 0.3))
    assert held["metallic"] == (0.25,) and held["roughness"] == (0.5,)
    assert held["ior"] == (1.5,) and held["specular"] == (1.0,) and held["specular_color"] == (1.0, 1.0, 1.0)
    assert held["transmission"] == held["clearcoat"] == (0.0,)


def test_the_clearcoat_the_ior_the_specular_reflection_and_the_emissive_strength_reach_the_shader(rows):
    coated = rows["Coated"]

    held, inputs = drawn_with(coated), coated["inputs"]

    assert held["clearcoat"] == pytest.approx((0.8,)) and held["ior"] == pytest.approx((1.33,))
    assert held["specular_color"] == pytest.approx((0.9, 0.6, 0.2)) and held["emissive"] == (4.0, 2.0, 1.0)
    assert (inputs["clearcoat_roughness"]["channel"], inputs["clearcoat_roughness"]["scale"][0]) == ("g", pytest.approx(0.1))
    assert (inputs["specular"]["channel"], inputs["specular"]["scale"][3]) == ("a", pytest.approx(0.6))
    assert inputs["normal"]["scale"][:3] == [1.0, 1.0, 2.0] and inputs["normal"]["bias"][:3] == [-0.5, -0.5, -1.0]
    assert inputs["clearcoat_normal"]["scale"][:3] == [4.0, 4.0, 2.0]
    source = generated_preview_surface_shader(shape_of(coated).textures, False, "gltf_pbr").pixel_source
    assert source.count("mx_normalmap_float(") >= 3, "the base and the coat each turn a map of their own with the surface"


def test_the_sheen_of_a_cloth_reaches_the_shader_and_no_other_material_has_one(rows):
    cloth, plain = rows["Cloth"], rows["Plain"]

    assert drawn_with(cloth)["sheen_color"] == (0.75, 0.5, 0.25)
    roughness = cloth["inputs"]["sheen_roughness"]
    assert (roughness["channel"], roughness["scale"][3]) == ("a", 0.5)
    assert drawn_with(plain)["sheen_color"] == (0.0, 0.0, 0.0) and drawn_with(plain)["sheen_roughness"] == (0.0,)


def test_a_surface_that_bends_no_light_reflects_none(tmp_path: Path):
    air = {"KHR_materials_ior": {"ior": 1.0}, "KHR_materials_specular": {"specularTexture": {"index": 0}}}
    path = a_gltf_file(tmp_path, {"Air": {"extensions": air}})
    [row] = _native.SceneStage(str(path), "", str(tmp_path / "scratch")).drawing_textures().preview_surface_materials

    assert drawn_with(row)["ior"] == (1.0,) and drawn_with(row)["specular"] == (0.0,)


def test_what_transmits_light_is_glass_and_what_blends_by_its_alpha_is_not(rows):
    sheet, volume, blended, cut = (rows[name] for name in ("Sheet", "Volume", "Blended", "Cut"))

    assert sheet["glass"] and volume["glass"] and not blended["glass"] and not cut["glass"]
    assert sheet["see_through"] and volume["see_through"] and blended["see_through"] and cut["opaque"]
    assert drawn_with(sheet)["transmission"] == (0.75,) and drawn_with(sheet)["alpha"] == (1.0,)
    assert drawn_with(sheet)["thickness"] == (0.0,), "a sheet bends no light"
    transmitted = volume["inputs"]["transmission"]
    assert transmitted["channel"] == "r" and transmitted["scale"][0] == 0.5 and transmitted["bias"][0] == 0.0
    held = drawn_with(volume)
    assert held["thickness"] == pytest.approx((0.2,)) and held["alpha"] == pytest.approx((0.9,))
    assert held["alpha_mode"] == (1,) and held["alpha_cutoff"] == pytest.approx((0.4,))
    assert drawn_with(blended)["alpha"] == (0.25,) and drawn_with(blended)["alpha_mode"] == (2,)
    assert drawn_with(cut)["alpha_mode"] == (1,) and cut["inputs"]["alpha"]["channel"] == "a"
    assert hides_its_depth(volume), "its image says where it lets little light through, so any of it may"
    assert not any(map(hides_its_depth, (sheet, blended, cut)))
    only_copied = {**volume, "see_through": [], "copied": [(0, 0, 3, True)]}
    assert hides_its_depth(only_copied), "an instanced object's glass hides its depth as a mesh's does"
    assert not hides_its_depth({**only_copied, "copied": [(0, 0, 3, False)]})
    assert volume["opacity_mode"] == "transparent", "glass reflects where its image lets the light through"
    assert blended["opacity_mode"] == cut["opacity_mode"] == "presence"


def test_a_thickness_texture_bends_light_where_it_says_and_leaves_a_sheet_where_it_holds_none(rows):
    lens = rows["Lens"]

    thickness = lens["inputs"]["thickness"]
    assert (thickness["channel"], thickness["scale"][1], thickness["second_set"]) == ("g", 0.5, True)
    source = generated_preview_surface_shader(shape_of(lens).textures, True, "gltf_pbr").pixel_source
    assert "texcoord_1" in source
    colored = {**lens, "inputs": {**lens["inputs"], "base_color": [1.0, 0.5, 0.5]}}
    assert is_a_tinted_shell(colored), "its texture may hold no thickness somewhere"


def test_a_texture_s_transform_reaches_the_values_its_coordinates_are_placed_by(rows):
    lens = rows["Lens"]
    shader = generated_preview_surface_shader(shape_of(lens).textures, True, "gltf_pbr")

    held = values_of(shader, lens)

    assert [fed.name for fed in shape_of(lens).textures if fed.placed] == ["alpha", "base_color"]
    for name in ("alpha", "base_color"):
        # glTF's v runs down the image and USD's t up it.
        assert held[f"{name}_across_in2"] == (2.0, 0.0) and held[f"{name}_up_in2"] == (0.0, 4.0)
        assert held[f"{name}_moved_in2"] == (0.0, -3.0)
    assert "thickness_across_in2" not in held


def test_an_edited_opacity_changes_how_much_light_a_transmitting_surface_lets_through(tmp_path: Path):
    stage = _native.SceneStage(str(a_gltf_file(tmp_path, {"Sheet": MATERIALS["Sheet"]})), "", str(tmp_path / "scratch"))
    (row,) = stage.drawing_textures().preview_surface_materials

    stage.drive(f"{row['path']}/PreviewSurface", "inputs:opacity", 0.6)

    (edited,) = stage.drawing_textures().preview_surface_materials
    assert drawn_with(edited)["transmission"] == pytest.approx((0.4,))
    assert hides_its_depth(edited) and not hides_its_depth(row)


def test_each_call_of_a_surface_s_functions_holds_the_branch_of_its_own_kind_of_light(rows):
    """Fail-without-fix: each of a surface's calls holds every branch, three times the lights and
    shadows it draws with, and its shader takes over twice as long to build."""
    source = generated_preview_surface_shader(shape_of(rows["Plain"]).textures, False, "gltf_pbr").pixel_source

    assert "closureData.closureType" not in source
    for kind in ("CLOSURE_TYPE_REFLECTION", "CLOSURE_TYPE_INDIRECT", "CLOSURE_TYPE_TRANSMISSION"):
        assert f"mx_dielectric_bsdf<{kind}>(closureData, " in source
    assert "mx_uniform_edf<CLOSURE_TYPE_EMISSION>(closureData, " in source


@pytest.mark.parametrize("name", list(MATERIALS))
def test_the_fragment_of_each_material_compiles(name: str, rows, tmp_path: Path):
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc is not on PATH to compile the fragment with")
    row = rows[name]
    kind = SurfaceKind(shape_of(row), bool(row["see_through"]))

    fragment = surface_fragment(kind, generated_shader(kind), BINDINGS)

    assert (BEHIND_THE_GLASS_BINDING in fragment) is row["glass"]
    if row["glass"]:
        thickness = "thickness_texture_g" if name == "Lens" else f"{SURFACE}_thickness"
        bent = f"({thickness} > 0.0 ? {SURFACE}_ior : 1.0)"
        assert f"{bent}, {SURFACE}_roughness, {SURFACE}_ior);" in fragment, "a sheet scatters light it does not bend"
    assert fragment.index("    take_the_texture_coordinates(fragment, ") < fragment.rindex("discard_what_is_not_drawn(fragment);")
    (tmp_path / "fragment.slang").write_text(fragment)
    command = [slangc, "fragment.slang", "-entry", "main", "-stage", "fragment", "-target", "spirv", "-o", "fragment.spv"]
    run = subprocess.run(command, cwd=tmp_path, capture_output=True, text=True)
    assert run.returncode == 0, run.stderr


@pytest.mark.parametrize(
    "drawn", [SCENE_RENDER_COLOR_FRAGMENT_SLANG, SCENE_RENDER_DEPTH_FRAGMENT_SLANG, SCENE_RENDER_PICK_FRAGMENT_SLANG, None],
    ids=["color", "depth", "pick", "glass"],
)  # fmt: skip
def test_every_pass_drops_what_glass_s_alpha_cuts_away_before_it_draws(drawn: "str | None", rows):
    """What cuts glass away, which `test_scene_render_texture_coordinates.py` evaluates, runs in each
    pass ahead of what it draws."""
    if drawn is None:
        kind = SurfaceKind(shape_of(rows["Lens"]), True)
        drawn = surface_fragment(kind, generated_shader(kind), BINDINGS)
    dropping = drawn.index("void discard_what_is_not_drawn(")
    closed = drawn.index("\n}", dropping)
    # The stage itself: a see-through surface's `main` lays over what it works out in another.
    stage = drawn[drawn.rindex("    take_the_texture_coordinates(fragment, ") :]

    assert "discard_what_its_material_cuts_away(fragment);" in drawn[dropping:closed]
    assert "} else if (cuts_glass_away(record, cut_and_fade.y, fragment.texture_coordinates)) {\n        discard;" in drawn
    assert stage.index("discard_what_is_not_drawn(fragment);") < stage.index("return ")
