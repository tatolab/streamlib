# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What `SegmentBodyParts` hands on, read out of the multi-class selfie segmenter's answer: one
mask per body part, each from 0 where the part is not to 1 where it is."""

from __future__ import annotations

from dataclasses import dataclass

__all__ = [
    "BODY_PARTS_MODEL_INPUT_SIDE",
    "BODY_PARTS_MODEL_PIXEL_MEAN",
    "BODY_PARTS_MODEL_PIXEL_STD",
    "BodyPartClass",
    "BodyPartMasks",
    "body_part_masks_of",
]

#: The side of the square picture the segmenter reads.
BODY_PARTS_MODEL_INPUT_SIDE = 256

#: The per-channel mean and standard deviation a 0-1 RGB pixel is normalised by, so the
#: segmenter reads each channel from -1 to 1, as its metadata states.
BODY_PARTS_MODEL_PIXEL_MEAN = (0.5, 0.5, 0.5)
BODY_PARTS_MODEL_PIXEL_STD = (0.5, 0.5, 0.5)


class BodyPartClass:
    """The segmenter's classes, by their channel in its answer."""

    BACKGROUND = 0
    HAIR = 1
    BODY_SKIN = 2
    FACE_SKIN = 3
    CLOTHES = 4
    OTHER = 5


@dataclass(frozen=True)
class BodyPartMasks[Array]:
    """Each body part's mask, `[height, width]`, from 0 to 1."""

    person: Array
    hair: Array
    skin: Array
    clothes: Array


def body_part_masks_of[Array](likelihoods: Array) -> BodyPartMasks[Array]:
    """The masks in `likelihoods`, `[classes, height, width]`, how likely each pixel is to be
    each class, summing to 1 at each pixel. The person is everything but the background, so an
    accessory, the segmenter's other class, is part of the person and of no other mask; skin is
    the face's and the body's."""
    body_skin = likelihoods[BodyPartClass.BODY_SKIN]  # type: ignore[index]
    face_skin = likelihoods[BodyPartClass.FACE_SKIN]  # type: ignore[index]
    return BodyPartMasks(
        person=1.0 - likelihoods[BodyPartClass.BACKGROUND],  # type: ignore[index,operator]
        hair=likelihoods[BodyPartClass.HAIR],  # type: ignore[index]
        skin=body_skin + face_skin,
        clothes=likelihoods[BodyPartClass.CLOTHES],  # type: ignore[index]
    )
