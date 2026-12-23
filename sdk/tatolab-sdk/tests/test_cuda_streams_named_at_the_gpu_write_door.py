# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The GPU write door hands the CUDA streams an edit rides to the surface."""

from dataclasses import dataclass

import pytest

import tatolab.sdk.claimed_surface_pixel_access as pixel_access_module
from tatolab.sdk import ClaimedSurfacePixelAccess


@dataclass(frozen=True, init=False)
class DepthFrame(ClaimedSurfacePixelAccess):
    surface_id: str


class SurfaceRecordingItsCalls:
    dtype = None

    def __init__(self) -> None:
        self.calls: "list[object]" = []

    def written_on_cuda_streams(self, streams: "list[int]") -> None:
        self.calls.append(("written_on_cuda_streams", streams))

    def as_device_tensor(self) -> str:
        self.calls.append("as_device_tensor")
        return "the scope"


class GpuAccessOverOneSurface:
    def __init__(self) -> None:
        self.surface = SurfaceRecordingItsCalls()

    def surface_can_take_write_back(self, surface_id: str) -> bool:
        return True

    def claim_surface_against_producer_reuse(self, surface_id: str) -> object:
        return object()

    def resolve_surface(self, surface_id: str) -> SurfaceRecordingItsCalls:
        return self.surface


@pytest.mark.parametrize(
    ("streams", "calls_on_the_surface"),
    [
        (None, ["as_device_tensor"]),
        ([11, 12], [("written_on_cuda_streams", [11, 12]), "as_device_tensor"]),
    ],
)
def test_the_streams_are_named_before_the_scope_is_minted(
    monkeypatch: pytest.MonkeyPatch,
    streams: "list[int] | None",
    calls_on_the_surface: "list[object]",
) -> None:
    gpu_limited_access = GpuAccessOverOneSurface()
    monkeypatch.setattr(
        pixel_access_module,
        "gpu_limited_access_of_the_typed_read_in_progress",
        lambda: gpu_limited_access,
    )

    assert DepthFrame(surface_id="depth-3").writable(streams) == "the scope"

    assert gpu_limited_access.surface.calls == calls_on_the_surface
