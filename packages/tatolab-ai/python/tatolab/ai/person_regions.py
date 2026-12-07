# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The regions of a person mask much smaller than its largest region and apart from it, such as
a patch of wall the person's shadow darkens, which `SegmentBodyParts` cuts out of each mask."""

from __future__ import annotations

from typing import Any

__all__ = [
    "PERSON_REGION_GROWTH_STEPS_BETWEEN_CHECKS",
    "PERSON_REGION_SOFT_EDGE_WIDTH",
    "body_part_masks_kept_at",
    "regions_cut_out_of",
]

#: How many one-pixel steps each region's label grows between the checks of whether every
#: region is labelled whole; each check waits for the GPU.
PERSON_REGION_GROWTH_STEPS_BETWEEN_CHECKS = 16

#: How many pixels of the segmenter's side a region's soft edge, its pixels under 0.5, reaches
#: out at most; a cut region takes that many pixels around it with it.
PERSON_REGION_SOFT_EDGE_WIDTH = 4


def regions_cut_out_of(person: Any, smallest_kept_share: float) -> Any:
    """How much of each pixel of `person`, `[height, width]` from 0 to 1, is cut out: 1 on each
    region of pixels at 0.5 or more whose area is under `smallest_kept_share` of the largest
    region's, and on its soft edge, and 0 elsewhere. A region is pixels joined through their
    eight neighbours. `smallest_kept_share` 0 cuts out nothing."""
    import torch
    import torch.nn.functional as functional

    height, width = person.shape
    inside = person >= 0.5
    if smallest_kept_share <= 0.0 or not bool(inside.any()):
        return torch.zeros_like(person)
    # The regions are found at half the side, a quarter of the pixels to label; two regions
    # closer than a pixel or two of the mask are one there.
    coarse_inside = functional.max_pool2d(inside[None, None].float(), 2, ceil_mode=True)[0, 0] > 0
    coarse_height, coarse_width = coarse_inside.shape
    # Each pixel inside starts as a label of its own, 1 on; each step, each takes the largest
    # label beside it, so each region ends up labelled by the largest label in it.
    numbers = torch.arange(1, coarse_height * coarse_width + 1, device=person.device, dtype=torch.float32)
    labels = torch.where(coarse_inside, numbers.reshape(coarse_height, coarse_width), 0.0)
    while True:
        before = labels
        for _ in range(PERSON_REGION_GROWTH_STEPS_BETWEEN_CHECKS):
            labels = functional.max_pool2d(labels[None, None], 3, stride=1, padding=1)[0, 0] * coarse_inside
        if torch.equal(labels, before):
            break
    label_indices = labels.long().flatten()
    areas = torch.bincount(label_indices, minlength=coarse_height * coarse_width + 1)
    areas[0] = 0
    cut_label = (areas > 0) & (areas < smallest_kept_share * areas.max())
    coarse_cut = cut_label[label_indices].reshape(coarse_height, coarse_width)
    cut = coarse_cut.repeat_interleave(2, dim=0).repeat_interleave(2, dim=1)[:height, :width] & inside
    # The region's soft edge goes with it: the pixels under 0.5 around it, so none of it shows
    # once the cut is scaled to the frame's size. It stops at pixels of 0.5 or more, so a kept
    # region loses none of them.
    soft_edge = ~inside
    cut = cut.to(person.dtype)
    for _ in range(PERSON_REGION_SOFT_EDGE_WIDTH):
        cut = torch.maximum(cut, functional.max_pool2d(cut[None, None], 3, stride=1, padding=1)[0, 0] * soft_edge)
    return cut


def body_part_masks_kept_at(likelihoods: Any, smallest_kept_share: float, height: int, width: int) -> Any:
    """The body part masks at `height` by `width` out of the segmenter's `likelihoods`, `[1,
    side, side, classes]`, each with the regions `regions_cut_out_of` finds at the segmenter's
    side cut out."""
    import torch
    import torch.nn.functional as functional

    from .body_part_values import BodyPartClass, BodyPartMasks, body_part_masks_of

    cut_out = regions_cut_out_of(1.0 - likelihoods[0, :, :, BodyPartClass.BACKGROUND], smallest_kept_share)
    at_size = functional.interpolate(
        torch.cat([likelihoods[0], cut_out[..., None]], dim=-1).permute(2, 0, 1)[None],
        size=(height, width),
        mode="bilinear",
        align_corners=False,
    )[0]
    kept = 1.0 - at_size[-1]
    masks = body_part_masks_of(at_size[:-1])
    return BodyPartMasks(
        person=masks.person * kept,
        hair=masks.hair * kept,
        skin=masks.skin * kept,
        clothes=masks.clothes * kept,
    )
