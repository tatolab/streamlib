# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A MediaPipe model file is fetched once, at its pinned bytes, and never taken otherwise."""

from __future__ import annotations

import hashlib
import socket
import threading
from collections.abc import Iterator
from pathlib import Path

import pytest
from tatolab.ai.mediapipe_model_file import (
    BODY_PARTS_SEGMENTER_MODEL,
    FACE_LANDMARKER_MODEL,
    MediaPipeModel,
    ModelFileNotAsPinned,
    mediapipe_model_file,
)

MODEL_BYTES = b"a stand-in for the model"
MODEL_SHA256 = hashlib.sha256(MODEL_BYTES).hexdigest()


def stand_in_model(url: str, sha256: str = MODEL_SHA256) -> MediaPipeModel:
    return MediaPipeModel(
        name="face_landmarker", url=url, sha256=sha256, suffix=".task"
    )


def test_each_model_is_pinned_to_one_version_and_its_bytes() -> None:
    for model in (FACE_LANDMARKER_MODEL, BODY_PARTS_SEGMENTER_MODEL):
        assert "/latest/" not in model.url
        assert model.url.endswith(model.suffix)
        assert len(model.sha256) == 64
        int(model.sha256, 16)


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

    model = mediapipe_model_file(stand_in_model(served_model), cache)

    assert model.read_bytes() == MODEL_BYTES
    assert [path.name for path in cache.iterdir()] == [model.name]


def test_a_cached_model_is_taken_without_a_fetch(tmp_path: Path) -> None:
    cache = tmp_path / "cache"
    cache.mkdir()
    cached = cache / f"face_landmarker-{MODEL_SHA256[:16]}.task"
    cached.write_bytes(MODEL_BYTES)

    model = mediapipe_model_file(
        stand_in_model((tmp_path / "nothing-served-here").as_uri()), cache
    )

    assert model == cached


def test_a_fetch_of_other_bytes_is_refused_and_leaves_nothing(
    tmp_path: Path, served_model: str
) -> None:
    cache = tmp_path / "cache"

    with pytest.raises(ModelFileNotAsPinned):
        mediapipe_model_file(stand_in_model(served_model, "0" * 64), cache)

    assert list(cache.iterdir()) == []


def test_a_cached_file_of_other_bytes_is_fetched_again(
    tmp_path: Path, served_model: str
) -> None:
    cache = tmp_path / "cache"
    cache.mkdir()
    cached = cache / f"face_landmarker-{MODEL_SHA256[:16]}.task"
    cached.write_bytes(b"cut short")

    model = mediapipe_model_file(stand_in_model(served_model), cache)

    assert model.read_bytes() == MODEL_BYTES


@pytest.fixture
def silent_server() -> Iterator[str]:
    """A server that takes the connection and never answers."""
    listening = socket.create_server(("127.0.0.1", 0))
    accepted: list[socket.socket] = []

    def accept() -> None:
        try:
            connection, _ = listening.accept()
            accepted.append(connection)
        except OSError:
            pass

    accepting = threading.Thread(target=accept, daemon=True)
    accepting.start()
    try:
        yield f"http://127.0.0.1:{listening.getsockname()[1]}/face_landmarker.task"
    finally:
        listening.close()
        for connection in accepted:
            connection.close()


def test_a_server_that_sends_nothing_gives_up_and_leaves_nothing(
    tmp_path: Path, silent_server: str
) -> None:
    cache = tmp_path / "cache"

    with pytest.raises(OSError):
        mediapipe_model_file(stand_in_model(silent_server), cache, timeout_s=0.2)

    assert list(cache.iterdir()) == []
