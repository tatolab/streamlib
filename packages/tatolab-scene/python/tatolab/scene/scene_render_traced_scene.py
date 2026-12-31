# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The scene a Scene Render's shadow rays are traced through: the triangles of its vertex buffer,
each mesh where its record places it and each instanced object's once for each of its copies.

A mesh a corner's shader bends or moves, by a skin, blend shapes or a height map, and one a texture
cuts holes into, is not where its triangles alone say. Those are left out, and `holds_every_caster`
says so, for the lights whose shadows are drawn otherwise as well to keep those.
"""

from __future__ import annotations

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


class Casters:
    """The meshes of one drawing that cast a shadow by their triangles alone."""

    def __init__(self, textures: Any) -> None:
        first_corners = numpy.frombuffer(textures.meshes_shown[0], dtype="<u4").astype(numpy.int64)
        counts = numpy.diff(numpy.append(first_corners, textures.corner_count))
        records = numpy.frombuffer(textures.records, dtype="<f4").reshape(-1, 4)
        meshes = records[: len(first_corners) * _TEXELS_PER_MESH].reshape(-1, _TEXELS_PER_MESH, 4)
        surfaces = (meshes[:, 7, 2] == 0.0) & (numpy.rint(meshes[:, 8, 3]) == 0) & (counts >= 3)
        solid, cut_out = _opaque(textures, records, numpy.rint(meshes[:, 7, 0]).astype(numpy.int64))
        bent = (meshes[:, 9, 2] > 0.5) | (meshes[:, 10, 1] > 0.5) | (meshes[:, 12, 0] > 0.5)
        cast = surfaces & solid & ~cut_out & ~bent
        #: Whether no other mesh in the drawing casts a shadow, and no other thing does, camera cards
        #: among them.
        self.are_every_mesh = not bool((surfaces & solid & (cut_out | bent)).any())
        self.are_every_caster = self.are_every_mesh and not textures.card_shadow_casters[1]
        self.places = numpy.flatnonzero(cast)
        self.first_corners = first_corners[self.places]
        self.counts = counts[self.places] // 3 * 3
        self.of_copies = numpy.rint(meshes[self.places, 10, 3]) > 0
        # Each record holds where its transform takes each axis and the origin, a texel each.
        self.rows = meshes[self.places, :4, :3].transpose(0, 2, 1)

    @property
    def ranges(self) -> "list[tuple[int, int]]":
        """Each mesh's first corner and how many it has."""
        return list(zip(self.first_corners.tolist(), self.counts.tolist()))


def _opaque(textures: Any, records: "numpy.ndarray", materials: "numpy.ndarray") -> "tuple[numpy.ndarray, numpy.ndarray]":
    """Whether a surface of each of `materials`, by its index, below 0 for none, casts a shadow, and
    whether a texture says where, as the shadow pass draws it: from half opacity on."""
    solid, cut_out = numpy.ones(len(materials), bool), numpy.zeros(len(materials), bool)
    dressed = numpy.flatnonzero(materials >= 0)
    record = textures.first_material_texel + materials[dressed] * _native.DrawingTextures.TEXELS_PER_MATERIAL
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
    alone = numpy.flatnonzero(~casters.of_copies)
    parts = [_placed(casters.rows[alone], alone)]
    whole = numpy.ones((1, 3))
    told = [_told(casters, alone, whole, whole)]
    count = len(alone)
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
    then its first triangle and its color."""
    told = numpy.zeros((len(meshes), 2, 4), dtype="<f4")
    told[:, 0, 0] = casters.places[meshes]
    # A copy as flat as a sheet along an axis has a normal along it alone.
    told[:, 0, 1:] = 1.0 / numpy.where(numpy.abs(sizes) > 1e-6, sizes, 1e-6)
    told[:, 1, 0], told[:, 1, 1:] = casters.first_corners[meshes] // 3, colors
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
        #: size of the copy it is of each way, its first triangle in the vertices and its copy's color.
        self.placed_told = numpy.zeros((0, 2, 4), dtype="<f4")
        self._built_of: "tuple[Any, ...] | None" = None
        self._room = 0
        self._placed: "bytes | None" = None
        self._read: "tuple[Any, Casters | None]" = (None, None)

    def casters_of(self, textures: Any) -> Casters:
        """The casters of `textures`, read once from it."""
        if self._read[0] is not textures or self._read[1] is None:
            self._read = (textures, Casters(textures))
        assert self._read[1] is not None
        return self._read[1]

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
        built_of = (vertices, textures.vertices_generation, casters.places.tobytes())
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
            self.structure = gpu.build_scene_of_triangle_meshes(
                vertices, _CORNER_BYTES, casters.ranges, with_room.tobytes(), label="scene-render-traced-scene"
            )
            self._built_of, self._room = built_of, len(with_room)
        self._placed = laid_out
        return True

    def let_go(self) -> None:
        """Hold no structure."""
        self.structure = self._built_of = self._placed = None
        self._room = 0
