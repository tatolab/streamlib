# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Tensor read's GPU attribute exports its tensor through `torch.from_dlpack`.

A tensor storage buffer has no pixels, and its handle refuses a pixel lock, so
the bare view must reach the tensor's own capsule without taking one.
"""

from __future__ import annotations

import pytest

from tatolab.stream import TensorGpuAttribute
from tatolab.stream import claimed_surface_pixel_access as composable_module

POINTS_SHAPE = [468, 3]


class TensorSurfaceHandleStandIn:
    """A tensor storage buffer's handle: it states a shape, and refuses a
    pixel lock the way the engine's checked-out surface does."""

    def __init__(self, surface_id: str) -> None:
        self.surface_id = surface_id
        self.shape = list(POINTS_SHAPE)
        self.dlpack_calls = 0

    def lock(self, read_only: bool = True) -> None:
        raise RuntimeError("this surface is a tensor storage buffer, not pixels")

    def __dlpack_device__(self) -> tuple[int, int]:
        return (2, 0)

    def __dlpack__(
        self,
        stream: object | None = None,
        max_version: tuple[int, int] | None = None,
        dl_device: tuple[int, int] | None = None,
        copy: bool | None = None,
    ) -> str:
        self.dlpack_calls += 1
        return f"capsule-over-{self.surface_id}"


class GpuLimitedAccessOverTensorSurfaces:
    """The capability a typed read offers, over tensor storage buffers."""

    def __init__(self) -> None:
        self.resolved_surface_ids: list[str] = []

    def claim_surface_against_producer_reuse(self, surface_id: str) -> object:
        return object()

    def resolve_surface(self, surface_id: str) -> TensorSurfaceHandleStandIn:
        self.resolved_surface_ids.append(surface_id)
        return TensorSurfaceHandleStandIn(surface_id)


@pytest.fixture
def gpu_limited_access(monkeypatch: pytest.MonkeyPatch) -> GpuLimitedAccessOverTensorSurfaces:
    """Offered to every construction in the test, the way a typed read offers it."""
    offered = GpuLimitedAccessOverTensorSurfaces()
    monkeypatch.setattr(
        composable_module,
        "gpu_limited_access_of_the_typed_read_in_progress",
        lambda: offered,
    )
    return offered


def test_a_tensor_member_hands_back_its_capsule_with_no_pixel_lock(gpu_limited_access):
    """`torch.from_dlpack(t["points"])` off a Tensor read goes straight to the
    tensor's capsule rather than being refused as not-pixels."""
    points = TensorGpuAttribute(surface_id="points-1", dtype="float32", shape=(468, 3))

    assert points.__dlpack_device__() == (2, 0)
    assert points.__dlpack__() == "capsule-over-points-1"
    assert gpu_limited_access.resolved_surface_ids == ["points-1"]
