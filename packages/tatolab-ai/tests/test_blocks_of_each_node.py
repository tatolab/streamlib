# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A model node times its model loading and running on each frame, asked to or not."""

from __future__ import annotations

from collections.abc import Callable
from itertools import cycle
from types import SimpleNamespace
from typing import Any
from unittest.mock import MagicMock

import numpy
import pytest
import torch
from blocks_kept import BlocksKept
from mediapipe.tasks.python import vision
from tatolab.ai import face_landmarks, optical_flow
from tatolab.ai.optical_flow_values import (
    OPTICAL_FLOW_MODEL_INPUT_HEIGHT,
    OPTICAL_FLOW_MODEL_INPUT_WIDTH,
)
from torchvision.models.optical_flow import raft_small


def built_at_once(make: Callable[[], Any]) -> SimpleNamespace:
    """A computed value whose build has already given its first."""
    made = make()
    return SimpleNamespace(get=lambda: made)


def frames_to_read(*frames: Any) -> SimpleNamespace:
    left = list(frames)
    return SimpleNamespace(read=lambda: left.pop(0) if left else None)


def test_optical_flow_times_raft_loading_and_each_run_of_it(
    monkeypatch: pytest.MonkeyPatch, blocks: BlocksKept
) -> None:
    raft = raft_small(weights=None)
    monkeypatch.setattr("torchvision.models.optical_flow.raft_small", lambda **_: raft)
    monkeypatch.setattr(optical_flow, "gpu_a_model_runs_on", lambda node: torch.device("cpu"))
    monkeypatch.setattr(optical_flow, "computed", built_at_once)
    monkeypatch.setattr(optical_flow, "flow_model_input_kernel", MagicMock())
    monkeypatch.setattr(optical_flow, "NodeOutputTextureRing", MagicMock())
    monkeypatch.setattr(optical_flow, "TextureToWrite", MagicMock())
    monkeypatch.setattr(optical_flow.log, "info", lambda message, **attributes: None)
    model_input = torch.zeros(
        1, 3, OPTICAL_FLOW_MODEL_INPUT_HEIGHT, OPTICAL_FLOW_MODEL_INPUT_WIDTH
    )
    # Each frame imports the model's input, then the motion texture.
    surfaces = cycle([model_input, torch.zeros(4, 4, 2)])
    monkeypatch.setattr(torch, "from_dlpack", lambda surface: next(surfaces))
    frame = SimpleNamespace(surface_id="frame", width=4, height=4, timestamp_ns=0)

    each_frame = optical_flow.OpticalFlow.__wrapped__(
        video=frames_to_read(frame, frame), motion=MagicMock(), ctx=MagicMock()
    )
    for _ in range(3):
        each_frame(MagicMock())

    assert blocks.finished == [
        ("load: RAFT Small", False),
        ("find the motion", False),
        ("run in PyTorch: RAFT Small", False),
        ("find the motion", False),
    ]


def test_face_landmarks_times_its_landmarker_loading_and_each_run_of_it(
    monkeypatch: pytest.MonkeyPatch, blocks: BlocksKept
) -> None:
    landmarker = MagicMock()
    landmarker.detect_for_video.return_value = SimpleNamespace(face_landmarks=[])
    monkeypatch.setattr(face_landmarks, "mediapipe_model_file", lambda model: "a model")
    monkeypatch.setattr(vision.FaceLandmarker, "create_from_options", lambda options: landmarker)
    monkeypatch.setattr(face_landmarks, "computed", built_at_once)
    monkeypatch.setattr(
        numpy, "from_dlpack", lambda frame, device: numpy.zeros((4, 4, 4), numpy.uint8)
    )

    each_frame = face_landmarks.FaceLandmarks.__wrapped__(
        video=frames_to_read(SimpleNamespace(timestamp_ns=0)),
        face_points=MagicMock(),
        blendshapes=MagicMock(),
        head_transform=MagicMock(),
        ctx=MagicMock(),
    )
    for _ in range(2):
        each_frame(MagicMock())

    assert blocks.finished == [
        ("load: Face Landmarker", False),
        ("run on the processor: Face Landmarker", False),
        ("find the face", False),
    ]
