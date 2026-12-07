# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Where the segmenter finds a person apart from the people in the frame: a patch of wall the
person's shadow darkens, found as a region of its own, much smaller than the person and not
touching them. `SegmentBodyParts` cuts such a region out of each mask."""

from __future__ import annotations

from typing import Any

__all__ = ["PERSON_REGION_GROWTH_STEPS_BETWEEN_CHECKS", "regions_cut_out_of"]

#: How many one-pixel steps each region's label grows between the checks of whether every
#: region is labelled whole; each check waits for the GPU.
PERSON_REGION_GROWTH_STEPS_BETWEEN_CHECKS = 16


def regions_cut_out_of(person: Any, smallest_kept: float) -> Any:
    """How much of each pixel of `person`, `[height, width]` from 0 to 1, is cut out: 1 on each
    region of pixels at 0.5 or more whose area is under `smallest_kept` of the largest region's,
    and on the pixels around it, and 0 elsewhere. A region is pixels joined through their eight
    neighbours. `smallest_kept` 0 cuts out nothing."""
    import torch
    import torch.nn.functional as functional

    height, width = person.shape
    inside = person >= 0.5
    if smallest_kept <= 0.0 or not bool(inside.any()):
        return torch.zeros_like(person)
    # Each pixel inside starts as a label of its own, 1 on; each step, each takes the largest
    # label beside it, so each region ends up labelled by the largest label in it.
    numbers = torch.arange(1, height * width + 1, device=person.device, dtype=torch.float32)
    labels = torch.where(inside, numbers.reshape(height, width), torch.zeros_like(person, dtype=torch.float32))
    while True:
        before = labels
        for _ in range(PERSON_REGION_GROWTH_STEPS_BETWEEN_CHECKS):
            labels = functional.max_pool2d(labels[None, None], 3, stride=1, padding=1)[0, 0] * inside
        if torch.equal(labels, before):
            break
    label_indices = labels.long().flatten()
    areas = torch.bincount(label_indices, minlength=height * width + 1)
    areas[0] = 0
    cut_label = (areas > 0) & (areas < smallest_kept * areas.max())
    cut = cut_label[label_indices].reshape(height, width).to(person.dtype)
    # The region's soft edge, under 0.5, goes with it.
    return functional.max_pool2d(cut[None, None], 3, stride=1, padding=1)[0, 0]
