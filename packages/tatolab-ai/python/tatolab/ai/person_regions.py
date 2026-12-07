# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The regions of a person mask much smaller than its largest region and apart from it, such as
a patch of wall the person's shadow darkens, which `SegmentBodyParts` cuts out of each mask."""

from __future__ import annotations

from typing import Any

from .background_seen import BACKGROUND_TAKEN_BELOW

__all__ = [
    "PERSON_REGION_GROWTH_STEPS_BETWEEN_CHECKS",
    "PERSON_REGION_SOFT_EDGE_WIDTH",
    "body_part_masks_kept_at",
    "regions_cut_out_of",
]

#: How many steps each region's label grows between the checks of whether every region is
#: labelled whole; each check waits for the GPU.
PERSON_REGION_GROWTH_STEPS_BETWEEN_CHECKS = 4

#: How many pixels of the segmenter's side a region's soft edge, its pixels under 0.5, reaches
#: out at most; a cut region takes that many pixels around it with it.
PERSON_REGION_SOFT_EDGE_WIDTH = 4


def regions_cut_out_of(
    person: Any, smallest_kept_share: float, split_by: Any = None, mostly_in: Any = None
) -> Any:
    """How much of each pixel of `person`, `[height, width]` from 0 to 1, is cut out: 1 on each
    region of pixels at 0.5 or more whose area is under `smallest_kept_share` of the largest
    region's, and on its soft edge, and 0 elsewhere. A region beside a pixel of `split_by`,
    `[height, width]` of 0 or 1, may have been cut off from a larger one by it, so it is cut out
    only where at least half its pixels are in `mostly_in`, of the same shape. A region is pixels
    joined through their eight neighbours. `smallest_kept_share` 0 cuts out nothing."""
    import torch
    import torch.nn.functional as functional

    height, width = person.shape
    inside = person >= 0.5
    if smallest_kept_share <= 0.0 or not bool(inside.any()):
        return torch.zeros_like(person)
    # Each pixel inside starts as a label of its own, its index 1 on. Each step, each takes the
    # largest label beside it, then the label of the pixel its label is the index of, which is
    # in its region and holds as large a label or larger: a label crosses a region in a few
    # steps, not one pixel a step. Each region ends up labelled by the largest label in it.
    numbers = torch.arange(1, height * width + 1, device=person.device, dtype=torch.long)
    labels = torch.where(inside.flatten(), numbers, 0)
    while True:
        before = labels
        for _ in range(PERSON_REGION_GROWTH_STEPS_BETWEEN_CHECKS):
            grown = functional.max_pool2d(labels.reshape(1, 1, height, width).float(), 3, stride=1, padding=1)
            labels = grown.flatten().long() * inside.flatten()
            labels = torch.maximum(labels, labels[(labels - 1).clamp(min=0)] * inside.flatten())
        if torch.equal(labels, before):
            break
    areas = _pixels_counted_by_label(labels, torch.ones_like(labels))
    areas[0] = 0
    cut_label = (areas > 0) & (areas < smallest_kept_share * areas.max())
    if split_by is not None and mostly_in is not None:
        beside = functional.max_pool2d(split_by[None, None].to(person.dtype), 3, stride=1, padding=1).flatten()
        split = _pixels_counted_by_label(labels, beside) > 0
        within = _pixels_counted_by_label(labels, mostly_in.flatten())
        cut_label &= ~split | (2.0 * within >= areas)
    cut = cut_label[labels].reshape(height, width)
    # The region's soft edge goes with it: the pixels under 0.5 around it, so none of it shows
    # once the cut is scaled to the frame's size. It stops at pixels of 0.5 or more, so a kept
    # region loses none of them.
    soft_edge = ~inside
    cut = cut.to(person.dtype)
    for _ in range(PERSON_REGION_SOFT_EDGE_WIDTH):
        cut = torch.maximum(cut, functional.max_pool2d(cut[None, None], 3, stride=1, padding=1)[0, 0] * soft_edge)
    return cut


def _pixels_counted_by_label(labels: Any, counted: Any) -> Any:
    """How many pixels of each label `counted`, 0 or 1 per pixel, holds, indexed by label from 0 to
    `labels.numel()`. An integer scatter, since on MPS `torch.bincount` and a float scatter over
    one label per pixel each run as one dispatch of hundreds of milliseconds, long enough for
    macOS to kill the other GPU work sharing the GPU."""
    import torch

    return torch.zeros(labels.numel() + 1, dtype=labels.dtype, device=labels.device).scatter_add_(
        0, labels, counted.to(labels.dtype)
    )


def body_part_masks_kept_at(
    likelihoods: Any,
    smallest_kept_share: float,
    height: int,
    width: int,
    background_shown: Any = None,
) -> Any:
    """The body part masks at `height` by `width` out of the segmenter's `likelihoods`, `[1,
    side, side, classes]`, each with the regions `regions_cut_out_of` finds at the segmenter's
    side cut out. Where `background_shown`, `[side, side]` of 0 or 1 as
    `BackgroundSeen.background_shown_in` hands it back, shows the background, a pixel the
    segmenter is less than `BACKGROUND_TAKEN_BELOW` sure of is cut out first, and a region those
    of them it took for the person leave apart is cut out only where it mostly shows the
    background, so a hand they cut off stays."""
    import torch
    import torch.nn.functional as functional

    from .body_part_values import BodyPartClass, BodyPartMasks, body_part_masks_of

    person = 1.0 - likelihoods[0, :, :, BodyPartClass.BACKGROUND]
    if background_shown is None:
        cut_out = regions_cut_out_of(person, smallest_kept_share)
    else:
        taken = background_shown * (person < BACKGROUND_TAKEN_BELOW).to(person.dtype)
        # Without the pixels taken back, what is left of a patch joined to the person only
        # through them is a region apart. Only those it took for the person can have split a
        # region off: wall it never did leaves a small patch beside it as apart as before.
        split_by = taken * (person >= 0.5).to(person.dtype)
        cut_out = torch.maximum(
            regions_cut_out_of(person * (1.0 - taken), smallest_kept_share, split_by, background_shown),
            taken,
        )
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
