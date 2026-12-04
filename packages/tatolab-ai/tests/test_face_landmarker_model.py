# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Face Landmarker's model file is fetched once, at its pinned bytes, and never taken otherwise."""

from __future__ import annotations

import hashlib
from pathlib import Path

import pytest
from tatolab.ai.face_landmarker_model import (
    ModelFileNotAsPinned,
    face_landmarker_model_file,
)

MODEL_BYTES = b"a stand-in for the model"
MODEL_SHA256 = hashlib.sha256(MODEL_BYTES).hexdigest()


@pytest.fixture
def served_model(tmp_path: Path) -> str:
    served = tmp_path / "served" / "face_landmarker.task"
    served.parent.mkdir()
    served.write_bytes(MODEL_BYTES)
    return served.as_uri()


def test_the_first_call_fetches_the_model_into_the_cache(
    tmp_path: Path, served_model: str
) -> None:
    cache = tmp_path / "cache"

    model = face_landmarker_model_file(cache, served_model, MODEL_SHA256)

    assert model.read_bytes() == MODEL_BYTES
    assert [path.name for path in cache.iterdir()] == [model.name]


def test_a_cached_model_is_taken_without_a_fetch(tmp_path: Path) -> None:
    cache = tmp_path / "cache"
    cache.mkdir()
    cached = cache / f"face_landmarker-{MODEL_SHA256[:16]}.task"
    cached.write_bytes(MODEL_BYTES)

    model = face_landmarker_model_file(
        cache, (tmp_path / "nothing-served-here").as_uri(), MODEL_SHA256
    )

    assert model == cached


def test_a_fetch_of_other_bytes_is_refused_and_leaves_nothing(
    tmp_path: Path, served_model: str
) -> None:
    cache = tmp_path / "cache"

    with pytest.raises(ModelFileNotAsPinned):
        face_landmarker_model_file(cache, served_model, "0" * 64)

    assert list(cache.iterdir()) == []


def test_a_cached_file_of_other_bytes_is_fetched_again(
    tmp_path: Path, served_model: str
) -> None:
    cache = tmp_path / "cache"
    cache.mkdir()
    cached = cache / f"face_landmarker-{MODEL_SHA256[:16]}.task"
    cached.write_bytes(b"cut short")

    model = face_landmarker_model_file(cache, served_model, MODEL_SHA256)

    assert model.read_bytes() == MODEL_BYTES
