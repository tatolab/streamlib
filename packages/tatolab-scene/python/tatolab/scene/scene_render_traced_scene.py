# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The scene a Scene Render's shadow rays are traced through: the triangles of its vertex buffer,
each mesh where its record places it and each instanced object's once for each of its copies.

A mesh a skin or blend shapes bend is built at rest, for `scene_render_bent_meshes_posed` to build
again at each picture's pose. One a height map moves, and one a texture cuts holes into, is not where
its triangles alone say. Those are left out, and `holds_every_caster` says so, for the lights whose
shadows are drawn otherwise as well to keep those.
"""

from __future__ import annotations

import copy
from functools import cached_property
from typing import Any

import numpy

from . import _native
from .scene_render_instances import CopiesDrawn
from .scene_render_lights_casting_shadows import MOST_SHADOW_TILES

#: What a vertex buffer the rays are traced through is used as beside the draws' use of it.
TRACED_USAGE = "acceleration_structure_input"
#: One placed mesh, as `build_scene_of_triangle_meshes` takes it.
_PLACED = numpy.dtype([("rows", "<f4", (3, 4)), ("mesh", "<u4"), ("mask", "<u4")])
_SEEN, _HIDDEN = 0xFF, 0
#: The most meshes placed, copies' among them: past it the copies cast no traced shadow.
MOST_PLACED = 1 << 16
_CORNER_BYTES = 4 * _native.DrawingTextures.FLOATS_PER_CORNER
_TEXELS_PER_MESH = _native.DrawingTextures.TEXELS_PER_MESH
_TEXELS_PER_MATERIAL = _native.DrawingTextures.TEXELS_PER_MATERIAL
#: The texels of a mesh's record after its transform's four and the three that turn its normals.
_BESIDE_ITS_TRANSFORM = slice(7, None)


class Casters:
    """The meshes of one drawing that cast a shadow by their triangles alone, once those are bent."""

    def __init__(self, textures: Any) -> None:
        first_corners = numpy.frombuffer(textures.meshes_shown[0], dtype="<u4").astype(numpy.int64)
        counts = numpy.diff(numpy.append(first_corners, textures.corner_count))
        records = numpy.frombuffer(textures.records, dtype="<f4").reshape(-1, 4)
        meshes = records[: len(first_corners) * _TEXELS_PER_MESH].reshape(-1, _TEXELS_PER_MESH, 4)
        surfaces = (meshes[:, 7, 2] == 0.0) & (numpy.rint(meshes[:, 8, 3]) == 0) & (counts >= 3)
        drawn_through = numpy.rint(meshes[:, 7, 0]).astype(numpy.int64)
        solid, cut_out = _opaque(textures, records, drawn_through)
        first = textures.first_material_texel
        materials = slice(first, first + (int(drawn_through.max(initial=-1)) + 1) * _TEXELS_PER_MATERIAL)
        # What all but `rows` and `pose` was read from: no array of it is written into again.
        self._read_from = (_beside_the_records(textures), meshes, materials, records[materials])
        by_blend_shapes, by_a_skin = meshes[:, 9, 2] > 0.5, meshes[:, 10, 1] > 0.5
        moved_by_heights = meshes[:, 12, 0] > 0.5
        cast = surfaces & solid & ~cut_out & ~moved_by_heights
        # One hidden since the drawing was laid out is of no object there is. It keeps its place among the
        # casters, so the structure stays as it was built.
        hidden = numpy.rint(meshes[:, 10, 3]) > len(textures.instanced)
        #: Whether no other mesh in the drawing casts a shadow, and no other thing does, camera cards
        #: among them.
        self.are_every_mesh = not bool((surfaces & solid & ~hidden & (cut_out | moved_by_heights)).any())
        self.are_every_caster = self.are_every_mesh and not textures.card_shadow_casters[1]
        self.places = numpy.flatnonzero(cast)
        self.first_corners = first_corners[self.places]
        self.counts = counts[self.places] // 3 * 3
        self.of_copies = numpy.rint(meshes[self.places, 10, 3]) > 0
        # Each record holds where its transform takes each axis and the origin, a texel each.
        self.rows = meshes[self.places, :4, :3].transpose(0, 2, 1)
        #: Whether a skin or blend shapes bend each, and where each bent one's corners start once posed,
        #: one mesh after another.
        self.bent = (by_blend_shapes | by_a_skin)[self.places]
        ends = numpy.cumsum(numpy.where(self.bent, self.counts, 0))
        self.first_posed = ends - numpy.where(self.bent, self.counts, 0)
        self.posed_corner_count = int(ends[-1]) if len(ends) else 0
        #: What bends them in this drawing: the records say where each mesh's weights and joints are, and
        #: hold those of every mesh last.
        self.pose = b""
        self._first_of_the_pose = 0
        if self.posed_corner_count:
            starts = [meshes[cast & by_blend_shapes, 9, 3], meshes[cast & by_a_skin, 10, 2]]
            self._first_of_the_pose = int(numpy.concatenate(starts).min())
            self.pose = self._pose_in(meshes, records)

    def _pose_in(self, meshes: "numpy.ndarray", records: "numpy.ndarray") -> bytes:
        return meshes[self.places[self.bent], 9:11].tobytes() + records[self._first_of_the_pose :].tobytes()

    def moved_to(self, textures: Any) -> "Casters | None":
        """The casters of `textures` where its meshes are these, moved or bent otherwise at most, and `None`
        where anything else of them may differ."""
        beside, meshes_before, materials, read_of_materials = self._read_from
        if _beside_the_records(textures) != beside:
            return None
        records = numpy.frombuffer(textures.records, dtype="<f4").reshape(-1, 4)
        meshes = records[: meshes_before.size // 4].reshape(meshes_before.shape)
        if not _hold_the_same(meshes[:, _BESIDE_ITS_TRANSFORM], meshes_before[:, _BESIDE_ITS_TRANSFORM]):
            return None
        if not _hold_the_same(records[materials], read_of_materials):
            return None
        moved = copy.copy(self)
        moved._read_from = (beside, meshes, materials, read_of_materials)
        moved.rows = meshes[self.places, :4, :3].transpose(0, 2, 1)
        if self.posed_corner_count:
            moved.pose = self._pose_in(meshes, records)
        return moved

    @cached_property
    def alone(self) -> "numpy.ndarray":
        """Which of these are of no instanced object."""
        return numpy.flatnonzero(~self.of_copies)

    @cached_property
    def told_alone(self) -> "numpy.ndarray":
        """What is told of each of those `alone`."""
        whole = numpy.ones((1, 3))
        return _told(self, self.alone, whole, whole)

    @cached_property
    def laid_out_as(self) -> "tuple[bytes, bytes]":
        """Which of the drawing's meshes these are, and which of them are bent."""
        return self.places.tobytes(), self.bent.tobytes()

    @property
    def ranges(self) -> "list[tuple[int, int]]":
        """Each mesh's first corner and how many it has."""
        return list(zip(self.first_corners.tolist(), self.counts.tolist()))


def _beside_the_records(textures: Any) -> "tuple[int, int, int, int, bool]":
    """What `Casters` reads of `textures` beside its records: its vertices, which say where each mesh's
    corners start, by their number."""
    return (
        textures.vertices_generation, textures.corner_count, textures.first_material_texel,
        len(textures.instanced), bool(textures.card_shadow_casters[1]),
    )


def _hold_the_same(some: "numpy.ndarray", others: "numpy.ndarray") -> bool:
    """Whether the texels of both hold the same bytes, two of a texel's floats compared at a time."""
    return some.shape == others.shape and numpy.array_equal(some.view("<u8"), others.view("<u8"))


def _opaque(textures: Any, records: "numpy.ndarray", materials: "numpy.ndarray") -> "tuple[numpy.ndarray, numpy.ndarray]":
    """Whether a surface of each of `materials`, by its index, below 0 for none, casts a shadow, and
    whether a texture says where, as the shadow pass draws it: from half opacity on."""
    solid, cut_out = numpy.ones(len(materials), bool), numpy.zeros(len(materials), bool)
    dressed = numpy.flatnonzero(materials >= 0)
    record = textures.first_material_texel + materials[dressed] * _TEXELS_PER_MATERIAL
    threshold, presence = records[record, 0], records[record, 1]
    opacity = records[record + 1 + _native.DrawingTextures.TEXELS_PER_MATERIAL_INPUT]
    by_a_texture = opacity[:, 3] > 0.5
    # Glass cut away by its alpha says so by a presence below 0.
    cut_out[dressed] = by_a_texture | (presence < 0.0)
    solid[dressed] = by_a_texture | (opacity[:, 0] >= numpy.where(threshold > 0.0, threshold, 0.5))
    return solid, cut_out


def placed_where_they_are(casters: Casters, copies: CopiesDrawn) -> "tuple[numpy.ndarray, numpy.ndarray, bool]":
    """Each mesh of `casters` placed as its record says, and those of each instanced object once for
    each of `copies`, scaled by the copy's size and moved to where it is; what is told of each beside
    that, as `TracedScene.placed_told` holds it; and whether all of them are placed, `MOST_PLACED` at
    most."""
    parts, told = [_placed(casters.rows[casters.alone], casters.alone)], [casters.told_alone]
    count = len(casters.alone)
    for each in copies.each_object:
        of_it = numpy.flatnonzero(
            casters.of_copies
            & (casters.first_corners >= each.first_corner)
            & (casters.first_corners < each.first_corner + each.corner_count)
        )
        count += len(of_it) * each.copies.copies
        if count > MOST_PLACED:
            return numpy.concatenate(parts), numpy.concatenate(told), False
        first = each.copies.first_instance - MOST_SHADOW_TILES
        placed = copies.rows_as_drawn[first : first + each.copies.copies]
        rows = casters.rows[of_it][None] * placed[:, None, 4:7, None]
        rows[..., 3] += placed[:, None, 0:3]
        meshes = numpy.tile(of_it, len(placed))
        parts.append(_placed(rows.reshape(-1, 3, 4), meshes))
        told.append(_told(casters, meshes, *(numpy.repeat(placed[:, at], len(of_it), axis=0) for at in (slice(4, 7), slice(8, 11)))))
    return numpy.concatenate(parts), numpy.concatenate(told), True


def _placed(rows: "numpy.ndarray", meshes: "numpy.ndarray") -> "numpy.ndarray":
    placed = numpy.zeros(len(meshes), dtype=_PLACED)
    placed["rows"], placed["mesh"], placed["mask"] = rows, meshes, _SEEN
    return placed


def _told(casters: Casters, meshes: "numpy.ndarray", sizes: "numpy.ndarray", colors: "numpy.ndarray") -> "numpy.ndarray":
    """Which of the drawing's meshes each of `meshes` is and what its normals take for its size,
    then its first triangle and its color, then where its posed triangles start, 1 for the first and 0
    where it is not bent."""
    told = numpy.zeros((len(meshes), 3, 4), dtype="<f4")
    told[:, 0, 0] = casters.places[meshes]
    # A copy as flat as a sheet along an axis has a normal along it alone.
    told[:, 0, 1:] = 1.0 / numpy.where(numpy.abs(sizes) > 1e-6, sizes, 1e-6)
    told[:, 1, 0], told[:, 1, 1:] = casters.first_corners[meshes] // 3, colors
    told[:, 2, 0] = numpy.where(casters.bent[meshes], casters.first_posed[meshes] // 3 + 1, 0)
    return told


class TracedScene:
    """The structure the rays of one Scene Render are traced through, built again where its triangles
    change and moved where they only stand elsewhere."""

    def __init__(self) -> None:
        #: What a dispatch binds, `None` while there is nothing to trace.
        self.structure: Any = None
        #: Whether every thing that casts a shadow is in it.
        self.holds_every_caster = False
        #: Whether every mesh that does is in it, camera cards or not.
        self.holds_every_mesh = False
        #: Of each mesh placed, in the order a ray names them: its number in the drawing, 1 over the
        #: size of the copy it is of each way, its first triangle in the vertices and its copy's color, and
        #: its first triangle among the posed ones.
        self.placed_told = numpy.zeros((0, 3, 4), dtype="<f4")
        self._built_of: "tuple[Any, ...] | None" = None
        self._room = 0
        self._placed: "bytes | None" = None
        self._read: "tuple[Any, Casters | None]" = (None, None)

    def casters_of(self, textures: Any) -> Casters:
        """The casters of `textures`, read once from it."""
        drawn, casters = self._read
        if drawn is not textures or casters is None:
            casters = (casters.moved_to(textures) if casters is not None else None) or Casters(textures)
            self._read = (textures, casters)
        return casters

    def follow(self, gpu: Any, textures: Any, vertices: Any, copies: CopiesDrawn) -> bool:
        """Have the rays meet what `textures` draws, whose corners the geometry buffer `vertices`
        holds, and `copies`; whether anything of it moved. Raises `RuntimeError` where the GPU has
        no room for it, holding nothing."""
        casters = self.casters_of(textures)
        placed, self.placed_told, all_of_them = placed_where_they_are(casters, copies)
        self.holds_every_caster = casters.are_every_caster and all_of_them
        self.holds_every_mesh = casters.are_every_mesh and all_of_them
        if not len(placed):
            moved = self.structure is not None
            self.let_go()
            return moved
        built_of = (vertices, textures.vertices_generation, casters.laid_out_as)
        held = self._built_of
        as_built = held is not None and held[0] is vertices and held[1:] == built_of[1:] and len(placed) <= self._room
        laid_out = placed.tobytes()
        if as_built and laid_out == self._placed:
            return False
        if as_built:
            self._placed = None
            self.structure.place(laid_out)
        else:
            self.let_go()
            # Room for as many again of a number of copies that climbs.
            grows = bool(casters.of_copies.any())
            room = min(2 * len(placed), MOST_PLACED) if grows else len(placed)
            with_room = numpy.concatenate([placed, numpy.resize(placed, max(room - len(placed), 0))])
            with_room["mask"][len(placed) :] = _HIDDEN
            boxes = numpy.frombuffer(_native.boxes_laid_out(textures), dtype="<f4").reshape(-1, 6)[casters.places]
            self.structure = gpu.build_scene_of_triangle_meshes(
                vertices, _CORNER_BYTES, casters.ranges, with_room.tobytes(), label="scene-render-traced-scene",
                built_again=numpy.flatnonzero(casters.bent).tolist(), boxes=boxes.tobytes(),
            )
            self._built_of, self._room = built_of, len(with_room)
        self._placed = laid_out
        return True

    def let_go(self) -> None:
        """Hold no structure."""
        self.structure = self._built_of = self._placed = None
        self._room = 0
