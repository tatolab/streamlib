# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A node's output textures, one engine-pooled slot per frame.

A frame drawn in a pass list declares the ring as the texture it exports, with
`frame.export(ring, width, height)`, and writes the frame the engine picked
for it, `frame.exported(ring)`, once the list has run: the engine picks the
slot as it runs the list, so the node makes no acquire of its own. A frame
drawn outside a pass list asks `next_texture_for_this_frame` for its slot.

The cross-process sibling of the engine's `TextureRing` (which is
same-process-only by design — its slots are non-exportable and Path-1-only, so
no helper can resolve them). This ring names a node output pool the engine
owns: each frame asks it for the next slot, and the answer is a fresh
`<slot>#<generation>` id, registered with the surface-share service so a
consumer in another process can resolve it.

The engine, not this class, decides which slot is next: one a consumer still
holds — claimed by a typed cast, or resolved — is skipped and never rewritten,
so a downstream node holding an earlier output keeps seeing its pixels.
While nobody holds anything the pool rotates through a slot for the frame being
written and one for each frame the links out of the node may still claim, their
mailbox depths and borrow quotas together, so a frame a mailbox queued is never
recycled under it; or through `depth` slots, where that is more. It grows while consumers
hold frames, and at its cap refuses by name: the producer drops its own frame,
and never waits on a consumer. A frame nobody claimed stays resolvable for
that many publishes; after that its id is refused as recycled, never answered
with newer pixels.
"""

from __future__ import annotations

import uuid
from typing import Union

from ._gpu_protocols import (
    GpuContextFullAccess,
    GpuContextLimitedAccess,
)
from ._gpu_surface_protocols import GpuSurfaceHandle

__all__ = ["NodeOutputTextureRing"]

STANDARD_RING_DEPTH = 3

_GpuContextWithAcquireTexture = Union[GpuContextLimitedAccess, GpuContextFullAccess]


class NodeOutputTextureRing:
    """Output textures a node publishes frames from, one slot per frame."""

    def __init__(
        self,
        texture_format: str,
        texture_usage: "list[str]",
        depth: int = STANDARD_RING_DEPTH,
    ) -> None:
        # `bool` is an `int` subclass; a ring of depth `True` is a bug.
        if not isinstance(depth, int) or isinstance(depth, bool):
            raise ValueError(
                f"depth must be an int, got {depth!r} — a ring holds a whole "
                f"number of textures"
            )
        if depth < 1:
            raise ValueError(
                f"a ring of depth {depth} holds no texture to publish from — "
                f"depth must be at least 1, and the standard depth is "
                f"{STANDARD_RING_DEPTH}"
            )
        self._texture_format = texture_format
        self._texture_usage = texture_usage
        self._depth = depth
        self._node_output_pool_key = f"node-output-texture-ring-{uuid.uuid4().hex}"

    @property
    def depth(self) -> int:
        """How many slots the pool rotates through before its links' mailboxes and borrow quotas."""
        return self._depth

    @property
    def output_pool_key(self) -> str:
        """The name of the engine's node output pool this ring publishes through, which a pass
        list exporting through the ring names it by."""
        return self._node_output_pool_key

    @property
    def texture_format(self) -> str:
        """The format of every texture the ring publishes."""
        return self._texture_format

    @property
    def texture_usage(self) -> "list[str]":
        """The usage of every texture the ring publishes."""
        return list(self._texture_usage)

    def next_texture_for_this_frame(
        self,
        gpu_context: _GpuContextWithAcquireTexture,
        width: int,
        height: int,
    ) -> GpuSurfaceHandle:
        """The slot this frame publishes into, from the engine's pool.

        The extent is asked per frame because it is usually the upstream
        producer's answer — whatever a camera negotiated arrives with its first
        frame. An extent change replaces the pool's slots with ones the new
        size, rather than publishing frames into slots the wrong size.

        Raises when every slot the pool may grow to is held by a consumer: the
        frame is dropped, and the next one asks again.
        """
        return gpu_context.acquire_texture_from_node_output_pool(
            self._node_output_pool_key,
            self._depth,
            width,
            height,
            self._texture_format,
            self._texture_usage,
        )
