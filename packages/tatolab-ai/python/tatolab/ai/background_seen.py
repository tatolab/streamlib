# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The background a still camera has seen behind the person, which `SegmentBodyParts` takes a
pixel the segmenter is less than sure of back as, where it shows the colour seen there before,
such as a patch of wall the segmenter takes for clothes beside the person."""

from __future__ import annotations

from typing import Any

__all__ = [
    "BACKGROUND_SEEN_BELOW",
    "BACKGROUND_REGION_CUT_BELOW",
    "BACKGROUND_SEEN_BLEND",
    "BACKGROUND_TAKEN_BELOW",
    "BackgroundSeen",
]

#: How likely to be of the person a pixel is at most for its colour to be remembered as the
#: background there.
BACKGROUND_SEEN_BELOW = 0.1

#: How much of a pixel's remembered background colour each frame that sees it again replaces,
#: so the memory follows light that changes slowly.
BACKGROUND_SEEN_BLEND = 0.2

#: How likely to be of the person a pixel is at most for it to be taken back as background. The
#: multi-class selfie segmenter is about 0.98 sure of all of a person but their edge, and less
#: than this sure of most of a patch of wall it takes for clothes.
BACKGROUND_TAKEN_BELOW = 0.95

#: How likely to be of the person a region left apart by the pixels taken back is, on average,
#: at most for it to be cut out with them: what is left of a patch of wall, and never a hand cut
#: off by a band of wall-coloured sleeve, which the segmenter is about 0.98 sure of.
BACKGROUND_REGION_CUT_BELOW = 0.97


class BackgroundSeen:
    """The colour each pixel of the segmenter's side last showed while it was background, and
    whether it ever was."""

    def __init__(self) -> None:
        self._colour: Any = None
        self._seen: Any = None

    def taken_as_background(self, person: Any, colour: Any, tolerance: float) -> Any:
        """How much of each pixel of `person`, `[height, width]` from 0 to 1, is taken back as
        background: 1 where it is less than `BACKGROUND_TAKEN_BELOW` likely to be of the person
        and its `colour`, `[height, width, 3]` from 0 to 1, lies within `tolerance` of the
        background seen there, and 0 elsewhere. The pixels seen as background now are then
        remembered. `tolerance` 0 takes none."""
        import torch

        if self._colour is None or self._colour.shape != colour.shape:
            self._colour = torch.zeros_like(colour)
            self._seen = torch.zeros_like(person, dtype=torch.bool)
        if tolerance > 0.0:
            near = torch.linalg.vector_norm(colour - self._colour, dim=-1) < tolerance
            taken = (self._seen & near & (person < BACKGROUND_TAKEN_BELOW)).to(person.dtype)
        else:
            taken = torch.zeros_like(person)
        background = person < BACKGROUND_SEEN_BELOW
        blended = torch.where(
            self._seen[..., None],
            self._colour + (colour - self._colour) * BACKGROUND_SEEN_BLEND,
            colour,
        )
        self._colour = torch.where(background[..., None], blended, self._colour)
        self._seen = self._seen | background
        return taken
