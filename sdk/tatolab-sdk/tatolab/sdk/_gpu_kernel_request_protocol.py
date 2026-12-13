# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A graphics kernel a node asks for in its frame, built off the frame: what
`GpuContextLimitedAccess.request_graphics_kernel` hands back.

A `typing.Protocol`: the runtime's native class is the only implementation,
held to it member for member by the wheel's conformance gate.
"""

from __future__ import annotations

from typing import Literal, Protocol

from ._gpu_protocols import GraphicsKernel
from ._runtime_lend import runtime_backed_protocol


@runtime_backed_protocol
class GraphicsKernelRequest(Protocol):
    """A graphics kernel asked for in a frame, built off the frame thread.

    `state` is `"building"` until the engine has built the kernel, then
    `"ready"`, or `"refused"` with `refusal` saying why. `kernel()` hands back
    the kernel once it is ready, the same object every time, and raises
    `GraphicsKernelNotReady` while it is building and `GraphicsKernelRefused`
    once it was refused. A graphics kernel lives as long as the GPU context, so
    a request dropped while building owes nothing.
    """

    @property
    def state(self) -> Literal["building", "ready", "refused"]:
        """Where the build is."""
        ...

    @property
    def refusal(self) -> str | None:
        """Why the engine refused to build the kernel, or `None`."""
        ...

    def kernel(self) -> GraphicsKernel:
        """The kernel, once it is ready: the same object every time."""
        ...
