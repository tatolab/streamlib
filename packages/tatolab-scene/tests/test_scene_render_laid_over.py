# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene Render lays its see-through surfaces over each other farthest first from wherever they are
seen, in passes that stay as they are: a camera moving among leaves and panes changes only which
corners each draws, so the frame program is never declared again for another order."""

from __future__ import annotations

import random
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import numpy
import pytest
from materialx_stand_ins import (
    NO_LIGHTS,
    NO_VERTEX_SHARED,
    StandInGpu,
    a_scene_render_s_materials,
    copies_what_is_behind,
    draws_far_sides,
    corners_drawn,
    draws_solid_parts,
    drawn_by,
    every_pass,
    is_matte,
    ready_passes,
)
from tatolab.scene.preview_surface_materialx import SurfaceShape, TextureFed, generated_preview_surface_shader, shape_of, values_of
from tatolab.scene.preview_surfaces_read_alike import read_as, shapes_read_alike
from tatolab.scene.scene_render_frame_program import FramePlan, ListsWalked, structure_of
from tatolab.scene.scene_render_glass import MOST_COPIES_BEHIND_THE_GLASS
from tatolab.scene.scene_render_laid_over import MOST_PLACES, MeshLaidOver, PlacesLaidOver, copies_of, in_parts
from tatolab.scene.scene_render_see_through import see_through_farthest_first
from test_preview_surfaces_through_materialx import the_surfaces


def meshes_of(groups: str, turn: int = 0) -> "list[MeshLaidOver]":
    """A mesh for each letter of `groups`, farthest first, `g` the only group of glass."""
    known = "".join(sorted(set("abcg")))
    return [MeshLaidOver(turn, known.index(each), each == "g", (3 * at, 3)) for at, each in enumerate(groups)]


def drawn_in_places(places: PlacesLaidOver) -> "list[tuple[str, int]]":
    return [
        ("copy" if place.group is None else "abcg"[place.group], len(place.corners)) for place in places.places if place.used
    ]


def test_each_mesh_is_drawn_after_those_behind_it_in_the_first_place_of_its_group():
    places = PlacesLaidOver()

    places.take(in_parts(meshes_of("aabacb"), 1, 8), 3, lambda parts: 8)

    assert drawn_in_places(places) == [("a", 2), ("b", 1), ("a", 1), ("c", 1), ("b", 1)]
    drawn = [corners for place in places.places for corners in place.corners]
    assert drawn == [(3 * at, 3) for at in range(6)], "every mesh in its order"


def test_another_order_keeps_the_places_and_one_needing_more_rounds_doubles_them():
    places = PlacesLaidOver()
    places.take(in_parts(meshes_of("abab"), 1, 8), 3, lambda parts: 8)
    held = places.places
    assert len(held) == 2 * 3

    places.take(in_parts(meshes_of("bbca"), 1, 8), 3, lambda parts: 8)
    assert places.places is held and drawn_in_places(places) == [("b", 2), ("c", 1), ("a", 1)]

    places.take(in_parts(meshes_of("bababa"), 1, 8), 3, lambda parts: 8)
    assert len(places.places) == 4 * 3
    places.take(in_parts(meshes_of("ab"), 1, 8), 3, lambda parts: 8)
    assert len(places.places) == 4 * 3, "an order needing fewer keeps them"


def test_past_the_rounds_there_are_an_order_is_kept_from_stretch_to_stretch():
    places = PlacesLaidOver()

    _parts, needed = places.take(in_parts(meshes_of("babababa"), 1, 8), 3, lambda parts: 2)

    assert needed == 5
    assert drawn_in_places(places) == [("a", 2), ("b", 2), ("a", 2), ("b", 2)]


def test_each_layer_of_glass_shows_the_one_behind_it():
    parts = in_parts(meshes_of("ggagggagg"), 1, 4)
    assert [[mesh.corners[0] // 3 for mesh in part] for part in parts[0]] == [[], [0, 1, 2], [3, 4], [5, 6, 7], [8]]
    assert copies_of(parts) == 4

    in_two_turns = in_parts([*meshes_of("gga"), *meshes_of("agg", turn=1)], 2, 1)
    assert [[len(part) for part in of_a_turn] for of_a_turn in in_two_turns] == [[0, 3], [1, 2]], (
        "glass drawn after what the color pass draws shows it, however few the layers"
    )


def a_street(tmp_path: Path, materials: int = 12, meshes: int = 40, corners: int = 3) -> "tuple[Any, list[Any]]":
    """A drawing of `materials` see-through surfaces of `meshes` meshes each, of `corners` corners, leaves cut out by textures feeding other inputs
    from one to the next and every fourth clear glass, strewn about, and views from all around it."""
    textures = the_surfaces(tmp_path).drawing_textures()
    pane = next(row for row in textures.preview_surface_materials if row["path"] == "/Looks/Glass")
    strewn = random.Random(7)

    def texture(image: int, channel: str, srgb: bool = False) -> "dict[str, Any]":
        return {"image": image, "channel": channel, "scale": [1.0] * 4, "bias": [0.0] * 4, "srgb": srgb, "wrap": ("repeat",) * 2}

    rows, corner = [], 0
    for index in range(materials):
        middles = [tuple(strewn.uniform(-5.0, 5.0) for _ in range(3)) for _ in range(meshes)]
        row = {**pane, "index": index, "path": f"/Looks/{index}"}
        if index % 4:
            fed = {
                "opacity": texture(index, "a"),
                "diffuseColor": texture(index, "rgb", srgb=True),
                "roughness": texture(index, "g"),
                "normal": texture(index, "rgb"),
            }
            kept = dict(list(fed.items())[: 1 + index % 4])
            row = {**row, "inputs": {**pane["inputs"], **kept}, "opacity": None, "glass": False}
        row["see_through"] = [(corner + corners * at, corners, middle) for at, middle in enumerate(middles)]
        corner += corners * meshes
        rows.append(row)
    see_through = [mesh for row in rows for mesh in row["see_through"]]
    drawing = SimpleNamespace(
        preview_surface_materials=rows, materialx_materials=[], see_through=see_through, images_read=([[]] * materials, []),
        meshes_shown=[
            numpy.array([first for first, _count, _middle in see_through], dtype="<u4").tobytes(),
            bytes(len(see_through)),
            numpy.array([(*middle, 0.1, 0.1, 0.1) for *_corners, middle in see_through], dtype="<f8").tobytes(),
            bytes(8 * len(see_through)),
            b"",
        ],
        **NO_VERTEX_SHARED,
        **NO_LIGHTS,
    )
    views = []
    for _ in range(12):
        eye, forward = [tuple(strewn.uniform(-1.0, 1.0) for _ in range(3)) for _ in range(2)]
        # What lies up to 45 degrees off the way it looks, and from 0.1 to 100 ahead.
        ahead = numpy.array(forward) / numpy.linalg.norm(forward)
        across = numpy.cross(ahead, (0.0, 1.0, 0.0))
        across /= numpy.linalg.norm(across)
        ways = (across, numpy.cross(ahead, across), 1.001 * ahead, ahead)
        columns = tuple((*way, -way @ numpy.array(eye) - (0.1001 if at == 2 else 0.0)) for at, way in enumerate(ways))
        views.append((columns, eye, forward, 0.1, 100.0, False))
    return drawing, views


def test_a_camera_turning_among_leaves_and_panes_never_changes_the_frame_program(tmp_path: Path):
    drawing, views = a_street(tmp_path)
    gpu = StandInGpu()
    materials = a_scene_render_s_materials(gpu)
    # Once, for the rounds their orders need and the kernels those need.
    for _ in range(3):
        for view in views:
            ready_passes(materials, gpu, drawing, view=view)

    lists = ListsWalked()
    structures = [structure_of(FramePlan(every_pass(materials, gpu, drawing, view)), lists)[0] for view in views]

    assert all(structure == structures[0] for structure in structures)
    seen = {materials.meshes.seen_through(view)[0].tobytes() for view in views}
    assert len(seen) == len(views), "while each view sees other meshes"
    kinds = {materials.surfaces.kinds[row["index"], True] for row in drawing.preview_surface_materials}
    assert len(kinds) == 2, "every leaf is drawn through one shader and every pane through another"
    passes = every_pass(materials, gpu, drawing, views[0])
    assert sum(map(copies_what_is_behind, passes)) == MOST_COPIES_BEHIND_THE_GLASS
    assert len(passes) <= MOST_PLACES + MOST_COPIES_BEHIND_THE_GLASS + 1
    ordered = materials.in_the_picture.ranges_laid_over.buffer
    assert all(each.arguments["index_ranges"] is ordered for each in passes if "draw_counts" in each.arguments)
    assert not all(place.used for place in materials.in_the_picture._places.places), "some places draw nothing here"


def test_another_order_writes_the_ranges_of_the_see_through_meshes_and_no_index(tmp_path: Path):
    drawing, views = a_street(tmp_path)
    gpu = StandInGpu()
    materials = a_scene_render_s_materials(gpu)
    for view in views:
        ready_passes(materials, gpu, drawing, view=view)
    seen = materials.in_the_picture
    indices, ranges = seen._indices.buffer, seen.ranges_laid_over.buffer
    written: "list[tuple[Any, int]]" = []
    for buffer in (indices, ranges):
        write = buffer.write
        buffer.write = lambda data, offset=0, buffer=buffer, write=write: written.append((buffer, len(data))) or write(data, offset)

    every_pass(materials, gpu, drawing, views[0])

    meshes = 12 * 40
    assert [buffer for buffer, _ in written] == [ranges], "the indices stay as the meshes are laid out"
    assert written[0][1] == 8 * meshes, "a range of each, in the order"
    every_pass(materials, gpu, drawing, views[0])
    assert len(written) == 1, "and none for the same view again"


def the_order_drawn(drawn: "list[Any]") -> "list[list[int]]":
    """The corners each pass of `drawn` draws, in order."""
    return [corners_drawn(each) for each in drawn if not copies_what_is_behind(each)]


def test_the_far_sides_are_drawn_farthest_first_from_wherever_they_are_seen(tmp_path: Path):
    drawing, views = a_street(tmp_path, corners=6)
    gpu = StandInGpu()
    materials = a_scene_render_s_materials(gpu)
    ready_passes(materials, gpu, drawing, view=views[0])
    panes = {first for row in drawing.preview_surface_materials if row["glass"] for first, _count, _middle in row["see_through"]}
    orders = set()

    for view in views:
        (far_sides,) = filter(draws_far_sides, every_pass(materials, gpu, drawing, view))
        firsts = [first for first, _ in see_through_farthest_first(drawing.see_through, view) if first in panes]
        assert corners_drawn(far_sides) == [first + at for first in firsts for at in range(3)]
        orders.add(tuple(firsts))

    assert len(panes) == 3 * 40 and len(orders) == len(views)


def test_ranges_whose_write_failed_are_written_again(tmp_path: Path):
    drawing, views = a_street(tmp_path)
    gpu = StandInGpu()
    materials = a_scene_render_s_materials(gpu)
    for view in views:
        ready_passes(materials, gpu, drawing, view=view)
    drawn = the_order_drawn(drawn_by(materials, gpu, drawing, view=views[0]))
    assert drawn != the_order_drawn(drawn_by(materials, gpu, drawing, view=views[1]))
    ranges = materials.in_the_picture.ranges_laid_over.buffer
    write = ranges.write

    def fails(data: bytes, offset: int = 0) -> None:
        raise RuntimeError("the write failed")

    ranges.write = fails
    with pytest.raises(RuntimeError, match="the write failed"):
        every_pass(materials, gpu, drawing, views[0])
    ranges.write = write

    assert the_order_drawn(drawn_by(materials, gpu, drawing, view=views[0])) == drawn


def test_every_mesh_is_drawn_once_whatever_the_order_and_the_solid_parts_take_in_them_all(tmp_path: Path):
    drawing, views = a_street(tmp_path)
    gpu = StandInGpu()
    materials = a_scene_render_s_materials(gpu)
    ready_passes(materials, gpu, drawing, view=views[0])

    for view in views:
        passes = every_pass(materials, gpu, drawing, view)
        enabled = materials.in_the_picture.enabled
        solid, *laid_over = [each for each in passes if each.enabled_by is None or enabled[each.enabled_by]]
        assert draws_solid_parts(solid) and not any(map(is_matte, laid_over))
        lights = [corners_drawn(each) for each in laid_over if not copies_what_is_behind(each) and not draws_far_sides(each)]
        assert sorted(corner for each in lights for corner in each) == list(range(12 * 40 * 3))
        assert corners_drawn(solid) == list(range(12 * 40 * 3))


def test_shapes_are_read_alike_where_one_shader_can_draw_them():
    colored = SurfaceShape((TextureFed("diffuseColor", "rgb", True), TextureFed("opacity", "a", False)), "UsdPreviewSurface", False)
    rough = SurfaceShape((TextureFed("opacity", "a", False), TextureFed("roughness", "g", False)), "UsdPreviewSurface", False)
    otherwise = SurfaceShape((TextureFed("opacity", "r", False),), "UsdPreviewSurface", False)
    raised = SurfaceShape((TextureFed("displacement", "r", False), TextureFed("opacity", "a", False)), "UsdPreviewSurface", False)
    gray = SurfaceShape((TextureFed("diffuseColor", "r", False),), "UsdPreviewSurface", False)
    pane = SurfaceShape((), "UsdPreviewSurface", True)

    drawn_as = shapes_read_alike([colored] * 5 + [rough, otherwise, raised, gray, pane])

    alike = SurfaceShape(
        (TextureFed("diffuseColor", "rgb", True), TextureFed("opacity", "a", False), TextureFed("roughness", "g", False)), "UsdPreviewSurface", False, 8
    )
    assert drawn_as[colored] == drawn_as[rough] == alike
    assert len(set(drawn_as.values())) == 5, "another channel, heights, a spread channel and glass are drawn apart"


@pytest.mark.parametrize("name, channel, srgb, value", [
    ("diffuseColor", "rgb", True, [0.18, 0.002, 1.5]), ("roughness", "g", False, [0.4]), ("normal", "rgb", False, [0.0, 0.0, 1.0]),
])  # fmt: skip
def test_a_value_read_through_a_texture_is_its_bias_whatever_the_texture_holds(
    name: str, channel: str, srgb: bool, value: "list[float]"
):
    textures = (TextureFed(name, channel, srgb),)
    row = {"model": "UsdPreviewSurface", "inputs": {name: value}, "glass": False}

    read = read_as(textures, row)

    assert shape_of(read).textures == textures
    held = values_of(generated_preview_surface_shader(textures, True), read)
    # Past the step taking a color to linear, where there is one.
    scale, bias = (
        held[f"{name}_{at}"] for at in (("scaled_in2", "biased_in2") if srgb else ("texture_scale", "texture_bias"))
    )
    assert isinstance(scale, tuple) and isinstance(bias, tuple)
    assert set(scale) == {0.0} and held[f"{name}_texture_file_image"] == 0
    assert bias[: len(value)] == pytest.approx(tuple(value))
    already = {**row, "inputs": {name: read["inputs"][name]}}
    assert read_as(textures, already) == already
