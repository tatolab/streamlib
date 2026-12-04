# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The picture the model tests read, and how a test fetches a pinned file."""

from __future__ import annotations

import os
from pathlib import Path

import pytest
from tatolab.ai.mediapipe_model_file import (
    MODEL_CACHE_DIRECTORY,
    MediaPipeModel,
    mediapipe_model_file,
)

#: MediaPipe's own sample portrait, a woman from the waist up against a plain wall, at its
#: pinned bytes: a picture in which the segmenter finds hair, skin and clothes.
PORTRAIT = MediaPipeModel(
    name="portrait",
    url="https://storage.googleapis.com/mediapipe-assets/portrait.jpg",
    sha256="a6f11efaa834706db23f275b6115058fa87fc7f14362681e6abe14e82749de3e",
    suffix=".jpg",
)


def offline_skip(what: str) -> None:
    """Skips the test only where the environment says the network is off."""
    if os.environ.get("TATOLAB_AI_TESTS_OFFLINE") == "1":
        pytest.skip(f"TATOLAB_AI_TESTS_OFFLINE=1: {what} cannot be fetched")


def fetched_or_skipped(pinned: MediaPipeModel) -> Path:
    """`pinned`, fetched once into the model cache; skipped only where the environment says the
    network is off."""
    offline_skip(pinned.name)
    return mediapipe_model_file(pinned, MODEL_CACHE_DIRECTORY)
