# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The face points wired into a Scene Render's `face_points`, as its vertex stage binds them: on
the GPU, where Face landmarks wrote them, with nothing read back. The frame program imports the
points held each frame and chooses between them and a buffer of no points by a selector, so
points arriving change nothing of its structure."""

from __future__ import annotations

from typing import Any

from tatolab.sdk import Tensor, log

from .scene_render_frame_program import Choice, ProgramImport
from .scene_render_shaders import MOST_FACE_POINTS

#: The attribute of a face points Tensor that holds the points, as Face landmarks names it.
FACE_POINTS_ATTRIBUTE = "points"

#: The type each face point's numbers are held in, as the vertex stage reads them.
FACE_POINTS_DTYPE = "float32"

#: The shape of the points Face landmarks writes, which the frame program imports until points
#: of another count arrive: 478 points of three numbers each.
FACE_LANDMARKS_POINTS_SHAPE = (478, 3)


def face_points_import_of(shape: "tuple[int, ...]") -> ProgramImport:
    """The frame program's import of face points of `shape`."""
    return ProgramImport("face points", FACE_POINTS_DTYPE, (), "storage_buffer", shape)


class FacePoints:
    """The face points a Scene Render draws its live faces over: the last points wired into its
    `face_points`, kept until new ones arrive, as Face landmarks keeps the last face it saw."""

    def __init__(self) -> None:
        self._held: Any = None
        self._count = 0
        self.imported = face_points_import_of(FACE_LANDMARKS_POINTS_SHAPE)
        """The frame program's import of the points held, of their shape: points of another
        count arriving make another import, which declares the program again."""
        # A buffer bound while no points are held, since every draw binds every binding.
        self._nothing_held: Any = None
        self._warned: "set[str]" = set()

    def take_up(self, arrived: "Tensor | None") -> None:
        """Hold the points of `arrived`, the newest Tensor `face_points` read, if any; a Tensor
        whose points the vertex stage cannot read is warned about once and leaves the points
        held before it."""
        if arrived is None:
            return
        refusal = self._refusal_of(arrived)
        if refusal is not None:
            if refusal not in self._warned:
                self._warned.add(refusal)
                log.warning(f"Scene Render draws no live face from the face points wired in: {refusal}")
            return
        points = arrived[FACE_POINTS_ATTRIBUTE]
        if tuple(points.shape) != self.imported.shape:
            self.imported = face_points_import_of(tuple(points.shape))
        self._held = points
        self._count = points.shape[0]

    @staticmethod
    def _refusal_of(arrived: Tensor) -> "str | None":
        """Why the vertex stage cannot read `arrived`'s points, or `None` when it can."""
        if FACE_POINTS_ATTRIBUTE not in arrived:
            return f"the Tensor holds no `{FACE_POINTS_ATTRIBUTE}`, only {sorted(arrived)}"
        points = arrived[FACE_POINTS_ATTRIBUTE]
        if not hasattr(points, "surface_id"):
            return f"its `{FACE_POINTS_ATTRIBUTE}` are on the CPU, not the GPU"
        if points.dtype != FACE_POINTS_DTYPE or len(points.shape) != 2 or points.shape[1] != 3:
            return (
                f"its `{FACE_POINTS_ATTRIBUTE}` are {points.dtype}{list(points.shape)}, not "
                f"{FACE_POINTS_DTYPE}[n, 3]"
            )
        if points.shape[0] > MOST_FACE_POINTS:
            return f"it holds {points.shape[0]} points, more than the {MOST_FACE_POINTS} it draws a face from"
        return None

    @property
    def count(self) -> int:
        """How many points are held, 0 for none."""
        return self._count

    def binding(self, gpu: Any) -> Choice:
        """What the frame program's vertex stage binds as `face_points`: a choice of its import
        of the held points, or of a buffer of no points while none are held."""
        return Choice((self._nothing_held_on(gpu), self.imported), 1 if self._held is not None else 0)

    def binding_in_a_pass_list(self, gpu: Any) -> Any:
        """What a pass list's vertex stage binds as `face_points`: the held points' tensor
        surface, or a buffer of no points while none are held."""
        return self._held.surface_id if self._held is not None else self._nothing_held_on(gpu)

    def frames_imported(self) -> "dict[ProgramImport, Any]":
        """The frame the import reads this frame: the held points, or none while none are
        held."""
        return {self.imported: self._held} if self._held is not None else {}

    def _nothing_held_on(self, gpu: Any) -> Any:
        if self._nothing_held is None:
            self._nothing_held = gpu.acquire_storage_buffer([1, 3], FACE_POINTS_DTYPE)
        return self._nothing_held
