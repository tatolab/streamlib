# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""MediaPipe's model files: each fetched once into the cache, at one pinned version, and taken
only when its SHA-256 is the one that version has."""

from __future__ import annotations

import hashlib
import os
import shutil
import tempfile
import urllib.request
from dataclasses import dataclass
from pathlib import Path

__all__ = [
    "BODY_PARTS_SEGMENTER_MODEL",
    "FACE_LANDMARKER_MODEL",
    "MODEL_CACHE_DIRECTORY",
    "MODEL_FETCH_TIMEOUT_S",
    "MediaPipeModel",
    "ModelFileNotAsPinned",
    "mediapipe_model_file",
]


@dataclass(frozen=True)
class MediaPipeModel:
    """One MediaPipe model file at a pinned version: where it is served and the SHA-256 of its
    bytes. `name` and `suffix` name the cached file."""

    name: str
    url: str
    sha256: str
    suffix: str


FACE_LANDMARKER_MODEL = MediaPipeModel(
    name="face_landmarker",
    url="https://storage.googleapis.com/mediapipe-models/face_landmarker/"
    "face_landmarker/float16/1/face_landmarker.task",
    sha256="64184e229b263107bc2b804c6625db1341ff2bb731874b0bcc2fe6544e0bc9ff",
    suffix=".task",
)

#: The multi-class selfie segmenter, which answers, for each pixel of a 256 x 256 picture, how
#: likely it is to be background, hair, body skin, face skin, clothes or another part of the
#: person, such as an accessory.
BODY_PARTS_SEGMENTER_MODEL = MediaPipeModel(
    name="selfie_multiclass_256x256",
    url="https://storage.googleapis.com/mediapipe-models/image_segmenter/"
    "selfie_multiclass_256x256/float32/1/selfie_multiclass_256x256.tflite",
    sha256="c6748b1253a99067ef71f7e26ca71096cd449baefa8f101900ea23016507e0e0",
    suffix=".tflite",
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


def mediapipe_model_file(
    model: MediaPipeModel,
    cache_directory: Path = MODEL_CACHE_DIRECTORY,
    timeout_s: float = MODEL_FETCH_TIMEOUT_S,
) -> Path:
    """`model`'s file in `cache_directory`, fetched from its URL when the cache holds none with
    the bytes its SHA-256 names. A fetch lands in a file of its own and moves into place only
    once its hash checks, so a download cut short, or two at once, never leaves a model that is
    not the pinned one. Raises `ModelFileNotAsPinned` when the fetched bytes differ, and
    `OSError` when the server sends nothing for `timeout_s` seconds."""
    cached_model = cache_directory / f"{model.name}-{model.sha256[:16]}{model.suffix}"
    if cached_model.is_file() and sha256_of(cached_model) == model.sha256:
        return cached_model
    cache_directory.mkdir(parents=True, exist_ok=True)
    descriptor, fetching = tempfile.mkstemp(
        dir=cache_directory, suffix=f"{model.suffix}.downloading"
    )
    os.close(descriptor)
    fetched = Path(fetching)
    try:
        with (
            urllib.request.urlopen(model.url, timeout=timeout_s) as response,
            open(fetched, "wb") as landing,
        ):
            shutil.copyfileobj(response, landing)
        fetched_sha256 = sha256_of(fetched)
        if fetched_sha256 != model.sha256:
            raise ModelFileNotAsPinned(
                f"{model.url} served a file whose SHA-256 is {fetched_sha256}, not the pinned "
                f"{model.sha256}"
            )
        os.replace(fetched, cached_model)
    finally:
        fetched.unlink(missing_ok=True)
    return cached_model
