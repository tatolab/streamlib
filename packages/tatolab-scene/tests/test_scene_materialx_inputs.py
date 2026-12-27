# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene's contents describe every input of the MaterialX document a material draws through on
the material's own row, and an edit or a wire gives one another value, which Scene Render draws
with in the shader it already has."""

from __future__ import annotations

import struct
import time
from pathlib import Path
from typing import Any

import pytest
import tatolab.scene
from tatolab.scene import PrimInput, _numbers_for
from tatolab.scene.materialx_inputs import DocumentInput, members_given
from tatolab.scene.materialx_relief import generated_material_shader
from tatolab.sdk import Asset
from test_scene_node import PrimInputs, ProjectContext, a_scene_node, logged, warned
from test_scene_render_materialx import (
    DRAW_ARGUMENTS,
    LIT_BY,
    TARGETS,
    VIEW,
    StandInGpu,
    StandInTextures,
    a_scene_render_s_materials,
    passes_until,
    drawn_by,
)

__all__ = ["logged", "warned"]

PARQUET_MATERIAL = "/World/Looks/Parquet"
FLOOR_ASSET = Asset("7d1f1c52-6e0c-4c0a-9d5e-3f1f5a0c8e21")

#: A parquet whose roughness is a noise times its node graph's `amount`, which two of the graph's
#: nodes take.
PARQUET = """<?xml version="1.0"?>
<materialx version="1.39" colorspace="lin_rec709">
  <nodegraph name="pattern">
    <input name="amount" type="float" value="0.5" uiname="Pattern Amount" uimin="0" uisoftmax="2" />
    <noise2d name="noise" type="float">
      <input name="amplitude" type="float" interfacename="amount" />
    </noise2d>
    <multiply name="scaled" type="float">
      <input name="in1" type="float" nodename="noise" />
      <input name="in2" type="float" interfacename="amount" />
    </multiply>
    <output name="rough" type="float" nodename="scaled" />
  </nodegraph>
  <image name="color" type="color3">
    <input name="file" type="filename" value="parquet_diff.png" colorspace="srgb_texture" />
  </image>
  <standard_surface name="surface" type="surfaceshader">
    <input name="base_color" type="color3" nodename="color" />
    <input name="diffuse_roughness" type="float" nodegraph="pattern" output="rough" />
    <input name="metalness" type="float" value="0.3" />
  </standard_surface>
  <surfacematerial name="parquet" type="material">
    <input name="surfaceshader" type="surfaceshader" nodename="surface" />
  </surfacematerial>
</materialx>
"""

FLOOR_USDA = """#usda 1.0
def Xform "World"
{
    def Mesh "Floor" (
        prepend apiSchemas = ["MaterialBindingAPI"]
    )
    {
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)]
        rel material:binding = </World/Looks/Parquet>
    }

    def Scope "Looks"
    {
        def Material "Parquet"
        {
            token outputs:mtlx:surface.connect = </World/Looks/Parquet/MaterialX.outputs:surface>

            def Shader "MaterialX"
            {
                uniform token info:implementationSource = "sourceAsset"
                uniform asset info:mtlx:sourceAsset = @./parquet.mtlx@
                uniform token info:mtlx:sourceAsset:subIdentifier = "parquet"
                token outputs:surface
            }
        }
    }
}
"""


class AFloor:
    """A Scene node holding a floor of `document`, looked at until its inputs are read."""

    def __init__(self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch, document: str = PARQUET) -> None:
        monkeypatch.setattr(tatolab.scene, "SCENE_INTERVAL_BETWEEN_LOOKS_MS", 0)
        (tmp_path / "parquet.mtlx").write_text(document)
        (tmp_path / "floor.usda").write_text(FLOOR_USDA)
        self.ctx = ProjectContext({FLOOR_ASSET.asset: tmp_path / "floor.usda"})
        self.wires = PrimInputs()
        self.each_frame, _, self.overrides, self.prims = a_scene_node(FLOOR_ASSET, prim_inputs=self.wires)

    def row(self, path: str) -> Any:
        return next(row for row in self.ctx.contents_reports[-1] if row["path"] == path)

    def look_until_described(self) -> Any:
        deadline = time.monotonic() + 30.0
        self.each_frame(self.ctx)
        while "described" not in self.row(PARQUET_MATERIAL):
            assert time.monotonic() < deadline, "the document's inputs were never reported"
            time.sleep(0.01)
            self.each_frame(self.ctx)
        return self.row(PARQUET_MATERIAL)

    def edit(self, properties: "dict[str, Any]") -> Any:
        self.overrides.value = self.ctx.editor({"path": PARQUET_MATERIAL, "properties": properties})["overrides"]
        self.each_frame(self.ctx)
        return self.row(PARQUET_MATERIAL)


@pytest.fixture
def floor(tmp_path: Path, monkeypatch: pytest.MonkeyPatch, logged: "list[str]") -> AFloor:
    return AFloor(tmp_path, monkeypatch)


def test_a_material_describes_every_input_its_documents_shader_reads(floor: AFloor):
    parquet = floor.look_until_described()

    described, properties = parquet["described"], parquet["properties"]
    assert described["surface:specular_roughness"] == {
        "label": "Specular Roughness",
        "kind": "number",
        "group": "Specular",
        "default": 0.2,
        "minimum": 0.0,
        "maximum": 1.0,
    }
    assert described["pattern:amount"] == {
        "label": "Pattern Amount",
        "kind": "number",
        "group": "pattern",
        "default": 0.5,
        "minimum": 0.0,
        "maximum": 2.0,
    }
    assert properties["surface:metalness"] == 0.3, "the document's own value"
    assert described["surface:coat_color"]["kind"] == "color" and properties["surface:coat_color"] == [1.0, 1.0, 1.0]
    assert described["surface:thin_walled"]["kind"] == "toggle" and properties["surface:thin_walled"] is False
    assert described["color:file"]["kind"] == "image" and properties["color:file"] == {"texture": "parquet_diff.png"}
    assert "surface:base_color" not in described, "a node feeds it, so no value of its own is drawn"
    assert not [name for name in described if name.endswith(("addressmode", "layer", "frameoffset"))]


def test_an_object_names_the_material_whose_inputs_are_shown_with_it(floor: AFloor):
    floor.look_until_described()

    assert floor.row("/World/Floor")["also_shows"] == PARQUET_MATERIAL
    assert "described" not in floor.row("/World/Floor"), "a material is described once, on its own row"
    assert "also_shows" not in floor.row("/World")
    assert not any("surface:" in line for line in floor.prims.writes[-1]), "its inputs are left to its row"


def test_an_edit_gives_an_input_its_value_and_taking_the_edit_back_gives_the_documents(floor: AFloor):
    floor.look_until_described()
    before = floor.overrides.value

    edited = floor.edit({"surface:metalness": 0.8, "surface:coat_color": [1, 0.5, 0.25], "surface:thin_walled": True})

    assert "float inputs:surface:metalness = 0.8" in floor.overrides.value
    assert edited["properties"]["surface:metalness"] == 0.8
    assert edited["properties"]["surface:coat_color"] == [1.0, 0.5, 0.25]
    assert edited["properties"]["surface:thin_walled"] is True
    assert edited["described"]["surface:metalness"]["default"] == 0.3
    floor.overrides.value = before
    floor.each_frame(floor.ctx)
    assert floor.row(PARQUET_MATERIAL)["properties"]["surface:metalness"] == 0.3


def test_an_edit_made_before_the_inputs_are_read_waits_for_them(floor: AFloor):
    floor.each_frame(floor.ctx)

    floor.edit({"surface:metalness": 0.8})

    assert floor.look_until_described()["properties"]["surface:metalness"] == 0.8


@pytest.mark.parametrize(
    ("name", "value", "why"),
    [
        ("surface:metalness", [0.1, 0.2, 0.3], "send a number"),
        ("surface:coat_color", 0.5, "send a list of 3 numbers"),
        ("surface:thin_walled", 1, "send true or false"),
        ("color:file", "other.png", "takes a picture"),
        ("surface:shininess", 0.5, "no property surface:shininess"),
    ],
)
def test_an_edit_an_input_does_not_take_is_refused_saying_what_it_does(floor: AFloor, name: str, value: Any, why: str):
    floor.look_until_described()

    with pytest.raises(ValueError, match=why):
        floor.ctx.editor({"path": PARQUET_MATERIAL, "properties": {"surface:metalness": 0.9, name: value}})
    assert floor.overrides.value == ""


def test_a_wire_drives_an_input_live_and_marks_it(floor: AFloor):
    floor.look_until_described()
    floor.wires.elements = [
        PrimInput(prim=PARQUET_MATERIAL, attribute="inputs:surface:coat_color", value=0.5),
        PrimInput(prim=PARQUET_MATERIAL, attribute="inputs:surface:metalness", value=0.75),
    ]
    floor.each_frame(floor.ctx)

    parquet = floor.row(PARQUET_MATERIAL)
    assert parquet["properties"]["surface:metalness"] == 0.75
    assert parquet["properties"]["surface:coat_color"] == [0.5, 0.5, 0.5], "a number goes to each component"
    assert parquet["wired"] == {
        "surface:coat_color": {"input": "prim_inputs", "element": 0},
        "surface:metalness": {"input": "prim_inputs", "element": 1},
    }
    floor.wires.elements = []
    floor.each_frame(floor.ctx)
    assert floor.row(PARQUET_MATERIAL)["properties"]["surface:metalness"] == 0.3


def test_a_document_materialx_writes_no_shader_for_is_named_once_and_shows_nothing(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, logged: "list[str]", warned: "list[str]"
):
    floor = AFloor(tmp_path, monkeypatch, "<materialx version='1.39'><broken")
    deadline = time.monotonic() + 30.0
    while not warned and time.monotonic() < deadline:
        floor.each_frame(floor.ctx)
        time.sleep(0.01)
    floor.each_frame(floor.ctx)

    assert len(warned) == 1 and "parquet.mtlx" in warned[0]
    assert "described" not in floor.row(PARQUET_MATERIAL) and "also_shows" not in floor.row("/World/Floor")


def test_every_node_taking_a_graphs_input_is_given_its_value(tmp_path: Path):
    document = tmp_path / "parquet.mtlx"
    document.write_text(PARQUET)
    shader = generated_material_shader(document, "parquet")

    given = members_given(shader, [("pattern:amount", [1.5]), ("surface:metalness", [1.0, 2.0]), ("gone:x", [1.0])])

    assert given == {"noise_amplitude": 1.5, "scaled_in2": 1.5}, "and none of another shape or node"
    assert members_given(shader, [("pattern:amount", [1e39])]) == {}, "nor one 32 bits cannot hold"
    assert members_given(shader, [("pattern:amount", [float("nan")])]) == {}, "nor one that is no number"


def test_a_given_value_is_drawn_with_in_the_shader_already_built(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, logged: "list[str]"
):
    document = tmp_path / "parquet.mtlx"
    document.write_text(PARQUET)
    gpu, textures, materials = StandInGpu(), StandInTextures(document), a_scene_render_s_materials()
    ((index, path, held, material, _, corners, given),) = textures.materialx_materials
    textures.materialx_materials = [(index, path, held, material, [("parquet_diff.png", 2)], corners, given)]
    passes_until(materials, gpu, textures, lambda drawn: bool(gpu.requests))
    gpu.requests[0].state = "ready"
    passes_until(materials, gpu, textures, bool)

    textures.materialx_materials = [
        (index, path, held, material, [("parquet_diff.png", 2)], corners, [("surface:metalness", [0.875])])
    ]
    (drawn,) = drawn_by(materials, gpu, textures, DRAW_ARGUMENTS, TARGETS, (64, 32), b"constants", LIT_BY, VIEW)

    metalness = next(
        member for member in generated_material_shader(document).uniforms.members if member.name == "surface_metalness"
    )
    assert struct.unpack_from("<f", drawn.arguments["bindings"]["pixelCB"], metalness.offset) == (0.875,)
    assert len(gpu.requests) == 1, "another value asks for no other kernel"


def test_whole_numbers_and_vectors_an_input_cannot_hold_are_not_drawn_with():
    octaves = DocumentInput({"label": "Octaves", "kind": "integer", "default": 3}, 1)
    assert [_numbers_for(octaves, value) for value in (8, 1 << 24, (1 << 24) + 1, 1 << 31)] == [(8.0,), (float(1 << 24),), None, None]
    assert octaves.shown([float(1 << 31)]) == (1 << 31) - 1, "a file may hold a greater one"
    coat = DocumentInput({"label": "Coat Color", "kind": "color", "default": [1.0, 0.5, 0.25]}, 3)
    assert [coat.shown(value) for value in ([0.5], [0.1, 0.2])] == [[0.5] * 3, [1.0, 0.5, 0.25]]
    metalness = DocumentInput({"label": "Metalness", "kind": "number", "default": 0.0}, 1)
    too_large = (1e39, -1e39, float("nan"))
    assert [metalness.shown([value]) for value in (0.5, 1e39, float("nan"))] == [0.5, 0.0, 0.0], "as it is drawn"
    assert _numbers_for(metalness, 0.8) == (0.8,) and not any(_numbers_for(metalness, value) for value in too_large)


def test_an_edit_refused_while_the_inputs_are_read_still_has_them_shown(floor: AFloor):
    floor.each_frame(floor.ctx)

    with pytest.raises(ValueError, match="send a number"):
        floor.edit({"surface:metalness": [1, 2, 3]})

    assert "surface:metalness" in floor.look_until_described()["properties"]
