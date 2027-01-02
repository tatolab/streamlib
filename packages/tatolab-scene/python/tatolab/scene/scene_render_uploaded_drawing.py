# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The GPU buffers and textures a Scene Render draws one drawing from: its vertices, its index
buffer, its records and deformations textures and its images."""

from __future__ import annotations

from typing import Any, Callable, Sequence

import numpy

from tatolab.sdk import log

from . import _native
from .scene_render_images import CLAMPED_IMAGES_BINDING, IMAGES_BINDING, ImageKernels, UploadedImages
from .scene_render_in_view import MeshesShown, RangesInView
from .scene_render_see_through import (
    INDEX_BYTES,
    VertexOfEachCorner,
    see_through_farthest_first,
)
from .scene_render_texels_copied_in_on_the_gpu import (
    COPIED_INTO_AND_SAMPLED_USAGE,
    CopiesSubmittedTogether,
    TexelsCopiedInOnTheGpu,
)

#: The records texture: four floats a texel.
DATA_TEXTURE_FORMAT = "rgba32_float"

#: The usage its textures are acquired with: the last frame's records are copied out of the records.
HELD_TEXTURE_USAGE = [*COPIED_INTO_AND_SAMPLED_USAGE, "copy_src"]

#: The name the records the last frame drawn read are held under.
RECORDS_BEFORE = "records before"

#: The views a drawing is always drawn through: the first camera's, and the editor view's, which its
#: pick pass draws through too.
THE_RENDER, THE_EDITOR_VIEW = "render", "editor view"


class UploadedDrawing:
    """The vertex and index buffers, the records texture and the images one drawing is uploaded
    into, each kept while the next drawing's fits the same size, and written again only when
    what it holds changed: a moved prim writes the records alone, and an image is uploaded once
    while drawings go on reading it."""

    def __init__(
        self,
        image_kernels: ImageKernels,
        vertex_usage: "Sequence[str]" = ("vertex",),
        copies: "CopiesSubmittedTogether | None" = None,
    ) -> None:
        #: The copies the frame reading this drawing is drawn after, once they are submitted.
        self._copies = CopiesSubmittedTogether() if copies is None else copies
        self._vertex_usage = list(vertex_usage)
        self._images = UploadedImages(image_kernels)
        self._held: "dict[str, Any]" = {}
        self._warned_of_the_records_before = False
        # What each held texture or buffer was last written with: its bytes, or a generation.
        self._written: "dict[str, Any]" = {}
        # The pixel buffers each float texture is filled through, by its name.
        self._filled_through: "dict[str, TexelsCopiedInOnTheGpu]" = {}
        self._vertex_of = VertexOfEachCorner()
        # The vertex buffer whose meshes are named, and the drawing it holds them of.
        self._named: "tuple[Any, Any] | None" = None
        # The ranges of the index buffer that each view draws, by the view's name.
        self._in_view = {THE_EDITOR_VIEW: RangesInView(nearest_first=True, as_they_are=True)}
        # What the records are of, and their bytes, as uploaded last and as the last frame drawn
        # read them.
        self._records_now: "tuple[Any, bytes] | None" = None
        self._records_drawn: "tuple[Any, bytes] | None" = None
        # Whether what the draws were handed by the last upload that returned may since have
        # been written over or let go, so the drawing must be uploaded again before it is drawn. What
        # an upload that was dropped had written by then stays written.
        self.must_be_uploaded_again = False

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
            self._copies.let_go_of(held)
            held.close()
        held = gpu.acquire_texture(width, height, texture_format, HELD_TEXTURE_USAGE, stays_in_the_node=True)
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
        usage: "Sequence[str]",
    ) -> Any:
        """A geometry buffer of `byte_size` bytes holding what `contents_key` stands for, whose
        bytes `data` makes only when they are written: the one held when it is the same size,
        written only when it holds something else, or a new one that replaces it once the GPU
        made it."""
        held = self._held.get(name)
        if held is not None and held.byte_size == byte_size:
            if self._written.get(name) != contents_key:
                self._write(name, contents_key, lambda: held.write(data()))
            return held
        # Made before the one held is let go, so a refusal leaves it as it was; the engine frees
        # the one let go once no draw reads it.
        made = gpu.create_geometry_buffer(data(), list(usage))
        self._held[name] = made
        self._written[name] = contents_key
        return made

    def _write(self, name: str, contents_key: Any, write: Callable[[], None]) -> None:
        """Have `write` fill `name` with what `contents_key` stands for. A write that fails may
        have landed, so `name` then stands for nothing and is written again."""
        self._written.pop(name, None)
        write()
        self._written[name] = contents_key

    def forget_what_was_written(self) -> None:
        """Write everything again at the next upload, as after one that failed part way
        through writing over what the drawing before reads."""
        self._written.clear()
        self.must_be_uploaded_again = True

    def _float_texture(self, gpu: Any, name: str, texels: bytes, rows: int) -> Any:
        width = _native.DrawingTextures.DATA_TEXTURE_WIDTH
        held = self._texture(gpu, name, width, rows, DATA_TEXTURE_FORMAT)
        if self._written.get(name) != texels:
            self._write(name, texels, lambda: self._fill(gpu, name, held, texels))
        return held

    def _fill(self, gpu: Any, name: str, texture: Any, texels: bytes) -> None:
        """Have the GPU copy `texels` into `texture`, the float texture `name`, with the frame's
        other copies, without waiting on the frames it still runs."""
        self._filled_through.setdefault(name, TexelsCopiedInOnTheGpu()).fill(
            gpu, texture, texels, numpy.float32, (self._copies, lambda: self._was_never_copied(name))
        )

    def _was_never_copied(self, name: str) -> None:
        """Have `name`, whose copy never reached the GPU, written again before a frame is drawn."""
        self._written.pop(name, None)
        self.must_be_uploaded_again = True

    def _keep_the_records_drawn(self, texels: bytes) -> None:
        """Have the GPU keep the records the last frame drawn read, ahead of `texels` written over
        them, where the texture they are kept in is held already."""
        records, before = self._held.get("records"), self._held.get(RECORDS_BEFORE)
        drawn = None if self._records_drawn is None else self._records_drawn[1]
        if records is None or before is None or drawn is None or drawn == texels:
            return
        if self._written.get("records") != drawn or self._written.get(RECORDS_BEFORE) == drawn:
            return
        if (before.width, before.height) == (records.width, records.height):
            self._copies.add(records, before, lambda: self._was_never_copied(RECORDS_BEFORE))
            self._written[RECORDS_BEFORE] = drawn

    def _deformations(self, gpu: Any, textures: Any) -> Any:
        """The deformations texture, written only when the drawing's blend shapes or skins
        changed: its texels are read from the drawing only then, as they can run to many
        megabytes."""
        width = _native.DrawingTextures.DATA_TEXTURE_WIDTH
        rows = textures.deformation_rows
        held = self._texture(gpu, "deformations", width, rows, DATA_TEXTURE_FORMAT)
        if self._written.get("deformations") != textures.deformations_generation:
            self._write(
                "deformations",
                textures.deformations_generation,
                lambda: self._fill(gpu, "deformations", held, textures.deformations),
            )
        return held

    def _name_the_meshes_of(self, vertex_buffer: Any, textures: Any) -> None:
        """Have a recording that counts each mesh count those of `textures`, which `vertex_buffer`
        now holds, by their paths on the stage."""
        named_before = self._named[1] if self._named is not None and self._named[0] is vertex_buffer else None
        self._named = None
        meshes = _native.meshes_laid_out(textures, named_before)
        if meshes is not None:
            vertex_buffer.name_the_meshes(*meshes)
        self._named = (vertex_buffer, textures)

    def in_view(self, gpu: Any, name: str, textures: Any, meshes: MeshesShown, view: Any) -> "dict[str, Any]":
        """What a draw of the whole index buffer takes beside it, for the view `name`, to draw only
        what `view` may see of `meshes`, those of `textures`, uploaded last, and every see-through one,
        farthest from `view`'s eye first. The view keeps its ranges until `let_go_of_the_view`."""
        ranges, corners = self._in_view.setdefault(name, RangesInView(nearest_first=True)), len(self._vertex_of.vertices)
        laid_over = see_through_farthest_first(textures.see_through, view)
        first = min((start for start, _ in laid_over), default=0)
        end = first + sum(count for _, count in laid_over)
        runs = [run for run in ((0, first), (first, end - first), (end, corners - end)) if run[1]]
        ranges.take_up(gpu, meshes, runs, view, laid_over)
        return {**ranges.drawn_from(0, corners), "index_count": corners}

    def ranges_in_view(self, name: str) -> "RangesInView | None":
        """The ranges `in_view` draws the index buffer by for `name`; `None` where no frame of it was."""
        return self._in_view.get(name)

    def let_go_of_the_view(self, name: str) -> None:
        """Keep the ranges of the view `name` no more; the engine frees them once no draw reads them."""
        self._in_view.pop(name, None)

    def records_before(self, gpu: Any) -> "tuple[Any, bool]":
        """A texture as large as the records' for a draw to bind beside them, and whether it holds
        the records the last frame drawn read: it does where they are of the same meshes and hold
        other values, which the motion is measured from, and is not to be read otherwise. Where the
        GPU refuses it, warned about once, what moves is taken as still."""
        assert self._records_now is not None, "a drawing is uploaded before a frame of it is laid out"
        (laid_out_as, texels), before = self._records_now, self._records_drawn
        changed = before is not None and before[0] == laid_out_as and before[1] != texels
        records, held = self._held["records"], self._held.get(RECORDS_BEFORE)
        if not changed and held is not None and (held.width, held.height) == (records.width, records.height):
            return held, False
        holding = before[1] if changed and before is not None else texels
        try:
            filled = self._float_texture(gpu, RECORDS_BEFORE, holding, records.height)
        except RuntimeError as refusal:
            if not self._warned_of_the_records_before:
                self._warned_of_the_records_before = True
                log.warning(f"Scene Render cannot measure how what it draws moves: {refusal}")
            return records, False
        self._warned_of_the_records_before = False
        return filled, changed

    def drawn(self) -> None:
        """A frame of the drawing uploaded last was drawn: the next one's motion is measured from
        its records."""
        self._records_drawn = self._records_now

    def upload(self, gpu: Any, textures: Any) -> "dict[str, Any]":
        """`textures` uploaded, as the arguments every draw of it takes."""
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
            self._vertex_usage,
        )
        self._name_the_meshes_of(vertex_buffer, textures)
        # The corners laid out, which a draw of the whole drawing draws, then those of its simpler meshes,
        # each as the vertex it shares. Every view draws from it, in its own order by its ranges.
        self._vertex_of.take_up(textures)
        vertices = self._vertex_of.vertices
        index_buffer = self._buffer(
            gpu, "indices", len(vertices) * INDEX_BYTES, ("indices", self._vertex_of.changes), vertices.tobytes, ["index"]
        )
        record_texels = textures.records
        self._keep_the_records_drawn(record_texels)
        records = self._float_texture(gpu, "records", record_texels, textures.record_rows)
        images = self._images.array(gpu, textures)
        deformations = self._deformations(gpu, textures)
        # A record is of the same mesh as before while the corners and what deforms them are.
        self._records_now = (
            (textures.vertices_generation, textures.deformations_generation, textures.record_rows, corners),
            record_texels,
        )
        self.must_be_uploaded_again = False
        return {
            "bindings": {
                "records": records,
                IMAGES_BINDING: images,
                CLAMPED_IMAGES_BINDING: images,
                "deformations": deformations,
            },
            "vertex_buffers": [vertex_buffer],
            "index_buffer": index_buffer,
            "index_type": "uint32",
            "index_count": corners,
        }
