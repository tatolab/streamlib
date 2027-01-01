# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The geometry a node holds on the GPU: the corners a draw reads and the
structures rays are traced through.

Each is a `typing.Protocol`: the runtime's native class is the only
implementation, held to it member for member by the wheel's conformance gate.
"""

from __future__ import annotations

from typing import Protocol

from ._runtime_lend import runtime_backed_protocol


@runtime_backed_protocol
class GeometryBuffer(Protocol):
    """A vertex or index buffer the engine holds, which its node fills again, or a kernel writes."""

    @property
    def byte_size(self) -> int:
        """How many bytes the buffer holds."""
        ...

    @property
    def usage(self) -> list[str]:
        """What the buffer was created to be used as, as `create_geometry_buffer` takes it."""
        ...

    def write(self, data: bytes, offset: int = 0) -> None:
        """Write `data` into the buffer from byte `offset` on, leaving every other byte as it was.

        A draw answered after this returns reads the new bytes; one answered
        before it began reads the old. A write past 1 MiB lands a mebibyte at a
        time, so a draw from another thread answered while it runs can read the
        new bytes of the mebibytes already landed and the old of the rest.
        Allowed while a frame runs. Bytes that do not fit raise, naming the
        buffer's size.
        """
        ...

    def name_the_meshes(self, first_vertices: list[int], names: list[str]) -> None:
        """Name the meshes this vertex buffer holds, one after another from its first vertex.

        `first_vertices` are where each begins, counted from where a draw binds
        the buffer, in order from 0, and `names` has one for each. A recording
        asked to count each mesh counts an indexed draw of triangles by these
        names, in place of those given before; two empty lists forget them. Such
        a recording draws each mesh by a draw of its own, in the same order, so
        a shader reading `SV_PrimitiveID` counts from 0 in each. Allowed while a frame runs.
        """
        ...


@runtime_backed_protocol
class AccelerationStructureHandle(Protocol):
    """An acceleration structure the engine built and holds.

    The object is the handle: a bottom-level structure is placed in a scene by
    `build_tlas`, and the top-level one it returns is what a trace, or a
    dispatch tracing rays inline, binds. No id string reaches Python, and nothing publishes an acceleration structure for
    another node to resolve.

    The engine holds the structure's device memory for as long as this object
    lives, and releases it when the last reference goes away. A scene keeps
    every bottom-level structure it instances alive, so dropping a BLAS a live
    TLAS uses frees nothing until the TLAS goes too.
    """

    @property
    def label(self) -> str:
        """The name this structure was built under, as engine logs show it."""
        ...

    def place(self, placed: bytes) -> None:
        """Have this scene, which `build_scene_of_triangle_meshes` returned,
        hold `placed`, as that call takes it, in place of what it held: no more
        meshes than it was built with. Allowed while a frame runs, and waits
        for none: what ran before it traces the meshes where they were."""
        ...
