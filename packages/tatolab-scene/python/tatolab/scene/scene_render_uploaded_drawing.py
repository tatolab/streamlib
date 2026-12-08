# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The GPU buffers and textures a Scene Render draws one drawing from: its vertices, its index
buffers, its records and deformations textures and its atlas."""

from __future__ import annotations

from typing import Any, Callable

import numpy

from . import _native
from .scene_render_see_through import corners_in_order, see_through_farthest_first

#: The records texture: four floats a texel.
DATA_TEXTURE_FORMAT = "rgba32_float"
#: The numpy type of each channel of the atlas, by the texture format the drawing names for it:
#: eight bits while every texture is, 16-bit floats once any is.
ATLAS_CHANNEL_TYPES = {"rgba8_unorm": numpy.uint8, "rgba16_float": numpy.float16}
SAMPLED_USAGE = ["texture_binding"]


def write_texels_into(handle: Any, data: bytes, width: int, rows: int, dtype: Any) -> None:
    """Write `data`, `rows` rows of `width` four-component texels of `dtype`, into `handle`."""
    handle.lock(read_only=False)
    try:
        handle.as_numpy()[:rows, :width] = numpy.frombuffer(data, dtype=dtype).reshape(
            rows, width, 4
        )
    finally:
        handle.unlock()


#: The index buffers a drawing is drawn through: the render's, and the editor view's, which
#: its pick pass draws through too.
INDEX_BUFFERS = ("indices", "editor indices")


class UploadedDrawing:
    """The vertex and index buffers and the records and atlas textures one drawing is uploaded
    into, each kept while the next drawing's fits the same size, and written again only when
    what it holds changed: a moved prim writes the records alone."""

    def __init__(self) -> None:
        self._held: "dict[str, Any]" = {}
        # What each held texture or buffer was last written with: its bytes, or the atlas's
        # generation.
        self._written: "dict[str, Any]" = {}

    def _texture(self, gpu: Any, name: str, width: int, height: int, texture_format: str) -> Any:
        held = self._held.get(name)
        if held is not None and (held.width, held.height, held.format) == (
            width,
            height,
            texture_format,
        ):
            return held
        if held is not None:
            # Forgotten before it is closed, so an acquisition that is refused leaves no closed
            # texture behind to be handed out again.
            del self._held[name]
            self._written.pop(name, None)
            held.close()
        held = gpu.acquire_texture(width, height, texture_format, SAMPLED_USAGE)
        self._held[name] = held
        self._written.pop(name, None)
        return held

    def _buffer(
        self,
        gpu: Any,
        name: str,
        byte_size: int,
        contents_key: Any,
        data: Callable[[], bytes],
        usage: str,
    ) -> Any:
        """A geometry buffer of `byte_size` bytes holding what `contents_key` stands for, whose
        bytes `data` makes only when they are written: the one held when it is the same size,
        written only when it holds something else, or a new one that replaces it once the GPU
        made it."""
        held = self._held.get(name)
        if held is not None and held.byte_size == byte_size:
            if self._written.get(name) != contents_key:
                held.write(data())
                self._written[name] = contents_key
            return held
        # Made before the one held is let go, so a refusal leaves it as it was; the engine frees
        # the one let go once no draw reads it.
        made = gpu.create_geometry_buffer(data(), [usage])
        self._held[name] = made
        self._written[name] = contents_key
        return made

    def forget_what_was_written(self) -> None:
        """Write everything again at the next upload, as after one that failed part way
        through writing over what the drawing before reads."""
        self._written.clear()

    def _float_texture(self, gpu: Any, name: str, texels: bytes, rows: int) -> Any:
        width = _native.DrawingTextures.DATA_TEXTURE_WIDTH
        held = self._texture(gpu, name, width, rows, DATA_TEXTURE_FORMAT)
        if self._written.get(name) != texels:
            write_texels_into(held, texels, width, rows, numpy.float32)
            self._written[name] = texels
        return held

    def _deformations(self, gpu: Any, textures: Any) -> Any:
        """The deformations texture, written only when the drawing's blend shapes or skins
        changed: its texels are read from the drawing only then, as they can run to many
        megabytes."""
        width = _native.DrawingTextures.DATA_TEXTURE_WIDTH
        rows = textures.deformation_rows
        held = self._texture(gpu, "deformations", width, rows, DATA_TEXTURE_FORMAT)
        if self._written.get("deformations") != textures.deformations_generation:
            write_texels_into(held, textures.deformations, width, rows, numpy.float32)
            self._written["deformations"] = textures.deformations_generation
        return held

    def index_buffer_for(self, name: str, textures: Any, view: Any) -> Any:
        """The index buffer `name` of `INDEX_BUFFERS`, as `upload` made it for `textures`,
        written to draw its see-through meshes farthest from `view`'s eye first. It is written
        only when that order changed, and never for a drawing with no see-through mesh."""
        held = self._held[name]
        if not textures.see_through:
            return held
        order = see_through_farthest_first(textures.see_through, view)
        # The order stands for the bytes, so `upload` writes the drawing's own order again.
        if self._written.get(name) != order:
            held.write(corners_in_order(max(textures.corner_count, 3), order))
            self._written[name] = order
        return held

    def upload(self, gpu: Any, textures: Any) -> "dict[str, Any]":
        """`textures` uploaded, as the arguments every draw of it takes but the index buffer,
        which each view takes from `index_buffer_for`; its index buffers are made in order."""
        # An empty scene draws three corners the vertex stage puts behind the camera, since a
        # draw of none is refused.
        corners = max(textures.corner_count, 3)
        vertex_bytes = corners * _native.DrawingTextures.FLOATS_PER_CORNER * 4
        # The vertices are read from the drawing only when they changed, as a drawing that only
        # moves its meshes keeps them, and they can run to many megabytes.
        vertex_buffer = self._buffer(
            gpu,
            "vertices",
            vertex_bytes,
            ("vertices", textures.vertices_generation),
            lambda: textures.vertices.ljust(vertex_bytes, b"\0"),
            "vertex",
        )
        # Made here, so a refusal leaves the last drawing drawn; each view orders its own.
        for name in INDEX_BUFFERS:
            self._buffer(
                gpu,
                name,
                corners * 4,
                ("in order", corners),
                lambda: numpy.arange(corners, dtype="<u4").tobytes(),
                "index",
            )
        records = self._float_texture(gpu, "records", textures.records, textures.record_rows)
        width, height = textures.atlas_width, textures.atlas_height
        atlas_format = textures.atlas_format
        atlas = self._texture(gpu, "atlas", width, height, atlas_format)
        if self._written.get("atlas") != textures.atlas_generation:
            write_texels_into(
                atlas, textures.atlas, width, height, ATLAS_CHANNEL_TYPES[atlas_format]
            )
            self._written["atlas"] = textures.atlas_generation
        return {
            "bindings": {
                "records": records,
                "atlas": atlas,
                "deformations": self._deformations(gpu, textures),
            },
            "vertex_buffers": [vertex_buffer],
            "index_type": "uint32",
            "index_count": corners,
        }
