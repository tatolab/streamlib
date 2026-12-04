# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Each body part's mask, read out of how likely each pixel is to be each class."""

from __future__ import annotations

import numpy
import pytest
from tatolab.ai.body_part_values import BodyPartClass, body_part_masks_of


def likelihoods_of(*pixel_classes: dict[int, float]) -> numpy.ndarray:
    """A `[6, 1, pixels]` answer whose pixel `i` is `pixel_classes[i]`."""
    likelihoods = numpy.zeros((6, 1, len(pixel_classes)), dtype=numpy.float32)
    for pixel, classes in enumerate(pixel_classes):
        for body_part_class, likelihood in classes.items():
            likelihoods[body_part_class, 0, pixel] = likelihood
    return likelihoods


def test_the_person_is_everything_but_the_background() -> None:
    masks = body_part_masks_of(
        likelihoods_of(
            {BodyPartClass.BACKGROUND: 1.0},
            {BodyPartClass.HAIR: 1.0},
            {BodyPartClass.OTHER: 1.0},
            {BodyPartClass.BACKGROUND: 0.25, BodyPartClass.CLOTHES: 0.75},
        )
    )

    assert masks.person[0].tolist() == pytest.approx([0.0, 1.0, 1.0, 0.75])


def test_skin_is_the_face_and_the_body() -> None:
    masks = body_part_masks_of(
        likelihoods_of(
            {BodyPartClass.FACE_SKIN: 1.0},
            {BodyPartClass.BODY_SKIN: 1.0},
            {
                BodyPartClass.FACE_SKIN: 0.5,
                BodyPartClass.BODY_SKIN: 0.25,
                BodyPartClass.HAIR: 0.25,
            },
        )
    )

    assert masks.skin[0].tolist() == pytest.approx([1.0, 1.0, 0.75])
    assert masks.hair[0].tolist() == pytest.approx([0.0, 0.0, 0.25])


def test_an_accessory_is_in_no_part_but_the_person() -> None:
    masks = body_part_masks_of(likelihoods_of({BodyPartClass.OTHER: 1.0}))

    assert masks.person[0, 0] == pytest.approx(1.0)
    for part in (masks.hair, masks.skin, masks.clothes):
        assert part[0, 0] == pytest.approx(0.0)
