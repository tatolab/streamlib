# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The segmenter's TFLite graph, run in torch, answers what MediaPipe's own segmenter does."""

from __future__ import annotations

import os
from pathlib import Path

import numpy
import pytest
from tatolab.ai.body_part_values import BODY_PARTS_MODEL_INPUT_SIDE, BodyPartClass
from tatolab.ai.mediapipe_model_file import (
    BODY_PARTS_SEGMENTER_MODEL,
    MODEL_CACHE_DIRECTORY,
    MediaPipeModel,
    mediapipe_model_file,
)
from tatolab.ai.tflite_graph_in_torch import same_padding


@pytest.mark.parametrize(
    ("extent", "kernel", "stride", "padding"),
    [(256, 3, 2, (0, 1)), (128, 3, 1, (1, 1)), (128, 1, 1, (0, 0)), (7, 5, 2, (2, 2))],
)
def test_same_padding_puts_an_odd_pixel_after(
    extent: int, kernel: int, stride: int, padding: tuple[int, int]
) -> None:
    assert same_padding(extent, kernel, stride) == padding


#: MediaPipe's own sample portrait, a woman from the waist up against a plain wall, at its
#: pinned bytes: a picture in which the segmenter finds hair, skin and clothes.
PORTRAIT = MediaPipeModel(
    name="portrait",
    url="https://storage.googleapis.com/mediapipe-assets/portrait.jpg",
    sha256="a6f11efaa834706db23f275b6115058fa87fc7f14362681e6abe14e82749de3e",
    suffix=".jpg",
)

#: The least share of the portrait's pixels each body part wins in MediaPipe's answer, so the
#: comparison covers every class the node reads, not only the background.
LEAST_SHARE_OF_EACH_PART = 0.01

#: How far the graph in torch may land from MediaPipe at any pixel and class. On a CPU it lands
#: within 4e-6; a wrong padding or resize lands 1e-2 or more away.
MOST_LIKELIHOOD_DIFFERENCE = 1e-4


def fetched_or_skipped(pinned: MediaPipeModel) -> Path:
    """`pinned`, fetched once into the model cache; skipped only where the environment says the
    network is off."""
    if os.environ.get("TATOLAB_AI_TESTS_OFFLINE") == "1":
        pytest.skip(f"TATOLAB_AI_TESTS_OFFLINE=1: {pinned.name} cannot be fetched")
    return mediapipe_model_file(pinned, MODEL_CACHE_DIRECTORY)


def the_portrait_at_the_segmenter_side() -> numpy.ndarray:
    """The portrait, RGB, squeezed to the segmenter's square as the node's stretch does."""
    from PIL import Image

    side = BODY_PARTS_MODEL_INPUT_SIDE
    with Image.open(fetched_or_skipped(PORTRAIT)) as portrait:
        squeezed = portrait.convert("RGB").resize(
            (side, side), Image.Resampling.BILINEAR
        )
    return numpy.asarray(squeezed, dtype=numpy.uint8)


def test_the_graph_in_torch_answers_what_mediapipe_does() -> None:
    import mediapipe
    import torch
    from mediapipe.tasks.python import vision
    from mediapipe.tasks.python.core.base_options import BaseOptions
    from tatolab.ai.tflite_graph_in_torch import TfliteGraphInTorch

    segmenter_model = fetched_or_skipped(BODY_PARTS_SEGMENTER_MODEL)
    picture = the_portrait_at_the_segmenter_side()
    segmenter = vision.ImageSegmenter.create_from_options(
        vision.ImageSegmenterOptions(
            base_options=BaseOptions(model_asset_path=str(segmenter_model)),
            output_confidence_masks=True,
            output_category_mask=False,
        )
    )
    try:
        mediapipe_answer = segmenter.segment(
            mediapipe.Image(image_format=mediapipe.ImageFormat.SRGB, data=picture)
        )
        mediapipe_likelihoods = numpy.stack(
            [
                mask.numpy_view().reshape(picture.shape[:2])
                for mask in mediapipe_answer.confidence_masks
            ],
            axis=-1,
        )
    finally:
        segmenter.close()

    graph = TfliteGraphInTorch(segmenter_model, torch.device("cpu"), torch.float32)
    with torch.inference_mode():
        scores = graph(
            torch.from_numpy(picture.astype(numpy.float32) / 127.5 - 1.0)[None]
        )
        likelihoods = torch.softmax(scores, dim=-1)[0].numpy()

    share_of_each_class = (
        numpy.bincount(
            mediapipe_likelihoods.argmax(-1).ravel(),
            minlength=mediapipe_likelihoods.shape[-1],
        )
        / mediapipe_likelihoods[..., 0].size
    )
    for body_part_class in (
        BodyPartClass.HAIR,
        BodyPartClass.BODY_SKIN,
        BodyPartClass.FACE_SKIN,
        BodyPartClass.CLOTHES,
    ):
        assert share_of_each_class[body_part_class] >= LEAST_SHARE_OF_EACH_PART, (
            share_of_each_class
        )
    assert likelihoods.shape == mediapipe_likelihoods.shape
    assert (
        numpy.abs(likelihoods - mediapipe_likelihoods).max()
        < MOST_LIKELIHOOD_DIFFERENCE
    )
