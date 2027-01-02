# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""MaterialX documents that differ in nothing but their values and the files they name are drawn
through one shader, each material's values and images in a slot of its own."""

from __future__ import annotations

import struct
from pathlib import Path
from typing import Any

import pytest
from materialx_stand_ins import (
    NO_LIGHTS,
    NO_VERTEX_SHARED,
    SHOWN_ANYWHERE,
    StandInGpu,
    a_document_s_row,
    a_scene_render_s_materials,
    corners_drawn,
    drawn_by,
    is_matte,
    passes_until,
    ready_passes,
    values_of_the_draw,
)

from tatolab.scene import scene_render_values_built_in
from tatolab.scene.materialx_relief import generated_material_shader
from test_scene_materialx_inputs import PARQUET, logged
from test_scene_render_materialx import warnings

__all__ = ["logged", "warnings"]


class Drawing:
    """A drawing of one opaque mesh for each of `rows`."""

    def __init__(self, rows: "list[dict[str, Any]]") -> None:
        self.materialx_materials = rows
        self.preview_surface_materials: "list[dict[str, Any]]" = []
        self.images_read: "tuple[list[list[int]], list[int]]" = ([[] for _ in rows], [])
        self.see_through: "list[Any]" = []
        self.meshes_shown = SHOWN_ANYWHERE
        self.__dict__.update(NO_VERTEX_SHARED)
        self.__dict__.update(NO_LIGHTS)


def a_look(folder: Path, name: str, metalness: float, amount: float = 0.5, written: str = PARQUET) -> Path:
    """A document like every other this writes, but for its metalness, its amount and its picture."""
    text = written.replace('value="0.3"', f'value="{metalness}"').replace('value="0.5"', f'value="{amount}"')
    document = folder / f"{name}.mtlx"
    document.write_text(text.replace("parquet_diff.png", f"{name}.png"))
    return document


def drawing_of(*documents: Path, given: "dict[int, Any] | None" = None) -> Drawing:
    return Drawing(
        [
            a_document_s_row(
                document,
                index=index,
                path=f"/Looks/{document.stem}",
                images=[(f"{document.stem}.png", 10 + index)],
                opaque=[(6 * index, 6)],
                given=(given or {}).get(index, []),
            )
            for index, document in enumerate(documents)
        ]
    )


def held_by_each_slot(drawn: Any, document: Path, member: str, kind: str = "f") -> "list[float]":
    """`member` of each surface's values in the draw `drawn`, in the order of their materials."""
    values, uniforms = values_of_the_draw(drawn), generated_material_shader(document).uniforms
    (count,) = struct.unpack_from("<i", values, 0)
    at = next(each.offset for each in uniforms.members if each.name == member)
    return [struct.unpack_from(f"<{kind}", values, 16 + slot * uniforms.size + at)[0] for slot in range(count)]


def test_documents_that_differ_in_values_and_files_share_a_kernel_and_a_draw(tmp_path: Path, logged):
    looks = [a_look(tmp_path, "oak", 0.25), a_look(tmp_path, "steel", 1.0, 0.75), a_look(tmp_path, "ash", 0.0)]
    gpu = StandInGpu()

    (drawn,) = ready_passes(a_scene_render_s_materials(gpu), gpu, drawing_of(*looks))

    assert len(gpu.requests) == 1 and corners_drawn(drawn) == [*range(18)]
    assert held_by_each_slot(drawn, looks[0], "surface_metalness") == [0.25, 1.0, 0.0]
    assert held_by_each_slot(drawn, looks[0], "color_file_image", "i") == [10, 11, 12]


def test_a_document_written_another_shader_is_drawn_apart(tmp_path: Path, logged):
    # The picture's color space is no value: the generator writes how it is read.
    read_as_it_is = PARQUET.replace(' colorspace="srgb_texture"', "")
    looks = [a_look(tmp_path, "oak", 0.25), a_look(tmp_path, "raw", 0.25, written=read_as_it_is), a_look(tmp_path, "ash", 0.5)]
    gpu = StandInGpu()

    drawn = ready_passes(a_scene_render_s_materials(gpu), gpu, drawing_of(*looks))

    assert len(gpu.requests) == 2 and len(drawn) == 2
    sources = [request.arguments["fragment_source"] for request in gpu.requests]
    assert sources[0] != sources[1]
    assert sorted(len(corners_drawn(each)) for each in drawn) == [6, 12]


def test_more_materials_than_a_draw_holds_take_another_draw_of_the_same_shader(tmp_path: Path, logged):
    looks = [a_look(tmp_path, f"look{number}", number / 64) for number in range(40)]
    gpu = StandInGpu()
    materials = a_scene_render_s_materials(gpu)

    drawn = ready_passes(materials, gpu, drawing_of(*looks))

    slots = materials.surfaces.slots(materials.surfaces.kinds[0, False])
    assert 1 < slots < 40 and len(drawn) == -(-40 // slots)
    assert len({request.arguments["fragment_source"] for request in gpu.requests}) == 1
    held = [value for each in drawn for value in held_by_each_slot(each, looks[0], "surface_metalness")]
    assert held == [number / 64 for number in range(40)]


def test_a_value_given_to_one_material_reaches_its_slot_alone(tmp_path: Path, logged):
    looks = [a_look(tmp_path, "oak", 0.25), a_look(tmp_path, "ash", 0.5)]
    gpu = StandInGpu()
    materials = a_scene_render_s_materials(gpu)
    ready_passes(materials, gpu, drawing_of(*looks))

    (edited,) = drawn_by(materials, gpu, drawing_of(*looks, given={1: [("surface:metalness", [0.875])]}))

    assert held_by_each_slot(edited, looks[0], "surface_metalness") == [0.25, 0.875]
    assert len(gpu.requests) == 1


def test_what_the_materials_of_a_draw_hold_alike_is_built_in_and_the_rest_read(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, logged
):
    monkeypatch.setattr(scene_render_values_built_in, "RESTED_AFTER_SECONDS", 0.0)
    looks = [a_look(tmp_path, "oak", 0.25), a_look(tmp_path, "ash", 0.5)]
    gpu, drawing = StandInGpu(), drawing_of(*looks)
    materials = a_scene_render_s_materials(gpu)
    ready_passes(materials, gpu, drawing)
    drawn_by(materials, gpu, drawing)
    drawn_by(materials, gpu, drawing)

    assert len(gpu.requests) == 2
    source = gpu.requests[1].arguments["fragment_source"]
    assert "surface_coat_built_in = 0.0;" in source and "surface_metalness_built_in" not in source
    read, built_in = source.index("#define surface_coat pixel_values"), source.index("#define surface_coat surface_coat_built_in")
    assert read < built_in, "the constant takes the place of what is read"
    gpu.build_all()
    (at_rest,) = drawn_by(materials, gpu, drawing)
    assert at_rest.kernel.label.endswith("with the values of /Looks/oak, /Looks/ash")
    assert held_by_each_slot(at_rest, looks[0], "surface_metalness") == [0.25, 0.5]


def test_a_shader_the_engine_refuses_leaves_every_material_of_it_matte_and_says_so(
    tmp_path: Path, logged, warnings: "list[str]"
):
    looks = [a_look(tmp_path, "oak", 0.25), a_look(tmp_path, "ash", 0.5)]
    gpu, drawing = StandInGpu(), drawing_of(*looks)
    materials = a_scene_render_s_materials(gpu)
    passes_until(materials, gpu, drawing, lambda _drawn: gpu.requests)
    gpu.requests[0].state, gpu.requests[0].refusal = "refused", "no room"

    passes_until(materials, gpu, drawing, lambda _drawn: len(warnings) == 2)

    assert all(map(is_matte, drawn_by(materials, gpu, drawing))) and len(gpu.requests) == 1
    assert any("oak.mtlx" in line and "no room" in line for line in warnings)
    assert any("ash.mtlx matte" in line and "oak.mtlx" in line for line in warnings)
