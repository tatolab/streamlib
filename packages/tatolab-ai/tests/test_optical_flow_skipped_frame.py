# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A frame Optical Flow skips while the renders run behind is still the frame the next motion
is measured from, as the Motion pin promises motion since the frame read before."""

from __future__ import annotations

from contextlib import contextmanager
from dataclasses import dataclass
from typing import Any, Iterator

import pytest

from tatolab.ai import optical_flow
from tatolab.ai.optical_flow import LoadedFlowModel, OpticalFlow

FRAME_WIDTH, FRAME_HEIGHT = 8, 4


@dataclass(frozen=True)
class Frame:
    surface_id: int
    width: int = FRAME_WIDTH
    height: int = FRAME_HEIGHT

    @property
    def timestamp_ns(self) -> int:
        return self.surface_id * 1_000


class Video:
    def __init__(self, frames: "list[Frame]") -> None:
        self.frames = frames

    def read(self) -> "Frame | None":
        return self.frames.pop(0) if self.frames else None


class Motion:
    def __init__(self) -> None:
        self.timestamps_ns: "list[int]" = []

    def write(self, texture: Any, timestamp_ns: int) -> None:
        self.timestamps_ns.append(timestamp_ns)


class ModelInputOfAFrame:
    """The kernel's tensor for one frame: every pixel holds the frame's surface id."""

    def __init__(self, surface_id: int) -> None:
        self.surface_id = surface_id

    @property
    @contextmanager
    def tensor_surface(self) -> Iterator[Any]:
        import torch

        yield torch.full((1, 3, FRAME_HEIGHT, FRAME_WIDTH), float(self.surface_id))


class ModelInputKernel:
    def apply_to_surface(self, gpu: Any, surface_id: int) -> ModelInputOfAFrame:
        return ModelInputOfAFrame(surface_id)


class Gpu:
    @contextmanager
    def resolve_surface(self, surface_id: int) -> Iterator[int]:
        yield surface_id


@dataclass
class FrameContext:
    gpu_limited_access: Gpu


class Raft:
    """RAFT, recording the two frames it measures each motion between."""

    def __init__(self) -> None:
        self.measured_between: "list[tuple[int, int]]" = []

    def __call__(self, before: Any, after: Any, num_flow_updates: int) -> "list[Any]":
        import torch

        self.measured_between.append((int(before.flatten()[0]), int(after.flatten()[0])))
        return [torch.zeros((1, 2, FRAME_HEIGHT, FRAME_WIDTH))]


class MotionTexture:
    @contextmanager
    def as_device_tensor(self) -> Iterator[Any]:
        import torch

        yield torch.zeros((FRAME_HEIGHT, FRAME_WIDTH, 2), dtype=torch.float16)


class MotionTextures:
    def __init__(self, *arguments: Any) -> None:
        pass

    def next_texture_for_this_frame(self, gpu: Any, width: int, height: int) -> MotionTexture:
        return MotionTexture()


class TextureToWrite:
    @staticmethod
    def of_texture(texture: MotionTexture, color: Any) -> MotionTexture:
        return texture


class PacedTurns:
    """The pacing's answer for each frame in turn: `False` skips it."""

    turns: "list[bool]" = []

    def __init__(self, model: str) -> None:
        pass

    def wait_for_the_turn_of_an_inference(self, ctx: Any, record_each_inference: bool) -> bool:
        return PacedTurns.turns.pop(0)


def test_the_motion_after_a_skipped_frame_is_measured_from_the_skipped_frame(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """Fail-without-fix: the skipped frame is set aside before RAFT reads it, and the next
    motion is measured from the frame before it."""
    pytest.importorskip("torch")
    raft = Raft()

    class Computed:
        def get(self) -> LoadedFlowModel:
            return LoadedFlowModel(model=raft, device="cpu")

    monkeypatch.setattr(optical_flow, "computed", lambda load: Computed())
    monkeypatch.setattr(optical_flow, "flow_model_input_kernel", lambda ctx: ModelInputKernel())
    monkeypatch.setattr(optical_flow, "NodeOutputTextureRing", MotionTextures)
    monkeypatch.setattr(optical_flow, "InferencePacedAroundTheRender", PacedTurns)
    monkeypatch.setattr(optical_flow, "TextureToWrite", TextureToWrite)
    PacedTurns.turns = [True, False, True]
    video = Video([Frame(1), Frame(2), Frame(3)])
    motion = Motion()
    each_frame = OpticalFlow.__wrapped__(video=video, motion=motion, ctx=None)
    frame_ctx = FrameContext(Gpu())

    for _ in range(3):
        each_frame(frame_ctx)

    assert raft.measured_between == [(2, 3)]
    assert motion.timestamps_ns == [1_000, 3_000]
