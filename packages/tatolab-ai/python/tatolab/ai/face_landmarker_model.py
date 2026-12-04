# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Face Landmarker's `.task` model file: fetched once into the cache, at one pinned version,
and taken only when its SHA-256 is the one that version has."""

from __future__ import annotations

import hashlib
import os
import shutil
import tempfile
import urllib.request
from pathlib import Path

__all__ = [
    "FACE_LANDMARKER_MODEL_SHA256",
    "FACE_LANDMARKER_MODEL_URL",
    "MODEL_CACHE_DIRECTORY",
    "MODEL_FETCH_TIMEOUT_S",
    "ModelFileNotAsPinned",
    "face_landmarker_model_file",
]

FACE_LANDMARKER_MODEL_URL = (
    "https://storage.googleapis.com/mediapipe-models/face_landmarker/"
    "face_landmarker/float16/1/face_landmarker.task"
)
FACE_LANDMARKER_MODEL_SHA256 = (
    "64184e229b263107bc2b804c6625db1341ff2bb731874b0bcc2fe6544e0bc9ff"
)
MODEL_CACHE_DIRECTORY = Path.home() / ".cache" / "tatolab" / "models"

#: How long the fetch waits for the server to connect or send more bytes before it gives up.
MODEL_FETCH_TIMEOUT_S = 30.0


class ModelFileNotAsPinned(Exception):
    """A model file whose bytes are not the pinned version's."""


def sha256_of(path: Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as opened:
        for chunk in iter(lambda: opened.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def face_landmarker_model_file(
    cache_directory: Path = MODEL_CACHE_DIRECTORY,
    url: str = FACE_LANDMARKER_MODEL_URL,
    sha256: str = FACE_LANDMARKER_MODEL_SHA256,
    timeout_s: float = MODEL_FETCH_TIMEOUT_S,
) -> Path:
    """The model file in `cache_directory`, fetched from `url` when the cache holds none with
    the bytes `sha256` names. A fetch lands in a file of its own and moves into place only once
    its hash checks, so a download cut short, or two at once, never leaves a model that is not
    the pinned one. Raises `ModelFileNotAsPinned` when the fetched bytes differ, and `OSError`
    when the server sends nothing for `timeout_s` seconds."""
    cached_model = cache_directory / f"face_landmarker-{sha256[:16]}.task"
    if cached_model.is_file() and sha256_of(cached_model) == sha256:
        return cached_model
    cache_directory.mkdir(parents=True, exist_ok=True)
    descriptor, fetching = tempfile.mkstemp(
        dir=cache_directory, suffix=".task.downloading"
    )
    os.close(descriptor)
    fetched = Path(fetching)
    try:
        with (
            urllib.request.urlopen(url, timeout=timeout_s) as response,
            open(fetched, "wb") as landing,
        ):
            shutil.copyfileobj(response, landing)
        fetched_sha256 = sha256_of(fetched)
        if fetched_sha256 != sha256:
            raise ModelFileNotAsPinned(
                f"{url} served a file whose SHA-256 is {fetched_sha256}, not the pinned {sha256}"
            )
        os.replace(fetched, cached_model)
    finally:
        fetched.unlink(missing_ok=True)
    return cached_model
