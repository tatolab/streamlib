# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A region of the person mask much smaller than the largest, apart from it, is cut out."""

from __future__ import annotations

import torch
from tatolab.ai.body_part_values import BodyPartClass
from tatolab.ai.person_regions import (
    PERSON_REGION_GROWTH_STEPS_BETWEEN_CHECKS,
    PERSON_REGION_SOFT_EDGE_WIDTH,
    _pixels_counted_by_label,
    body_part_masks_kept_at,
    regions_cut_out_of,
)


def a_person_mask(height: int = 32, width: int = 48) -> torch.Tensor:
    return torch.zeros(height, width)


def test_a_small_region_apart_from_the_person_is_cut_out_with_its_soft_edge():
    person = a_person_mask()
    person[4:28, 4:20] = 1.0  # the person, 384 pixels
    person[20:24, 30:34] = 0.9  # a shadow on the wall, 16 pixels
    person[19, 30:34] = 0.3  # its soft edge

    cut = regions_cut_out_of(person, 0.2)

    assert cut[20:24, 30:34].eq(1.0).all()
    assert cut[19, 30:34].eq(1.0).all(), "its soft edge goes with it"
    assert cut[4:28, 4:20].eq(0.0).all(), "the person stays"
    assert cut[:, :24].eq(0.0).all()


def test_a_region_at_least_the_smallest_kept_of_the_largest_stays():
    person = a_person_mask()
    person[4:28, 4:20] = 1.0  # 384 pixels
    person[4:28, 30:34] = 1.0  # a second person, 96 pixels: a quarter

    assert not regions_cut_out_of(person, 0.25).any()
    assert regions_cut_out_of(person, 0.3)[4:28, 30:34].eq(1.0).all()


def test_a_region_touching_the_person_at_a_corner_is_part_of_them():
    person = a_person_mask()
    person[4:20, 4:20] = 1.0
    person[20:22, 20:22] = 1.0  # a hand, joined at one corner

    assert not regions_cut_out_of(person, 0.5).any()


def test_a_long_winding_region_is_labelled_whole():
    side = PERSON_REGION_GROWTH_STEPS_BETWEEN_CHECKS * 16
    person = a_person_mask(14, side + 8)
    person[2, 2 : side + 2] = 1.0  # a thin arm, one label from end to end
    person[2:6, side + 2] = 1.0  # bending back
    person[6, 4 : side + 3] = 1.0
    person[10, 2:4] = 1.0  # a speck, 2 pixels

    cut = regions_cut_out_of(person, 0.02)

    assert cut[2, 2 : side + 2].eq(0.0).all() and cut[6, 4 : side + 3].eq(0.0).all()
    assert cut[10, 2:4].eq(1.0).all()


def test_nothing_is_cut_out_at_a_smallest_kept_of_0_or_from_an_empty_mask():
    person = a_person_mask()
    person[4:28, 4:20] = 1.0
    person[2, 40] = 1.0

    assert not regions_cut_out_of(person, 0.0).any()
    assert not regions_cut_out_of(a_person_mask(), 0.5).any()


def test_a_cut_region_takes_its_whole_soft_edge_and_no_more():
    person = a_person_mask()
    person[4:28, 4:16] = 1.0
    person[10:22, 28:44] = 0.4  # the shadow's soft edge, 4 pixels wide
    person[14:18, 32:40] = 0.9  # the shadow

    cut = regions_cut_out_of(person, 0.2)

    assert cut[10:22, 28:44].eq(1.0).all()
    assert cut[:, : 28 - PERSON_REGION_SOFT_EDGE_WIDTH].eq(0.0).all()


def test_every_body_part_mask_loses_a_small_region_apart_from_the_person_and_keeps_the_person():
    side = 32
    likelihoods = torch.zeros(1, side, side, 6)
    likelihoods[..., BodyPartClass.BACKGROUND] = 1.0
    likelihoods[0, 4:28, 4:16] = torch.tensor([0.0, 0.2, 0.3, 0.0, 0.5, 0.0])  # the person
    likelihoods[0, 20:24, 24:28] = torch.tensor([0.0, 0.25, 0.25, 0.25, 0.25, 0.0])  # a shadow

    masks = body_part_masks_kept_at(likelihoods, 0.2, side * 2, side * 2)

    for mask in (masks.person, masks.hair, masks.skin, masks.clothes):
        assert mask.shape == (side * 2, side * 2)
        assert mask[40:48, 48:56].eq(0.0).all(), "the shadow is cut out of every mask"
    assert masks.person[12:52, 12:28].eq(1.0).all(), "the person stays"
    assert masks.clothes[12:52, 12:28].allclose(torch.tensor(0.5))


def test_no_region_is_cut_out_of_the_masks_at_a_share_of_0():
    likelihoods = torch.zeros(1, 16, 16, 6)
    likelihoods[..., BodyPartClass.BACKGROUND] = 1.0
    likelihoods[0, 2:14, 2:8, BodyPartClass.BACKGROUND] = 0.0
    likelihoods[0, 2:14, 2:8, BodyPartClass.CLOTHES] = 1.0
    likelihoods[0, 12:14, 12:14, BodyPartClass.BACKGROUND] = 0.0
    likelihoods[0, 12:14, 12:14, BodyPartClass.HAIR] = 1.0

    masks = body_part_masks_kept_at(likelihoods, 0.0, 16, 16)

    assert masks.hair[12:14, 12:14].eq(1.0).all()


def test_counting_pixels_by_label_counts_as_bincount_does():
    labels = torch.tensor([0, 3, 3, 1, 0, 3, 6, 6, 1])
    counted = torch.tensor([0.0, 1.0, 0.0, 1.0, 1.0, 1.0, 0.0, 1.0, 1.0])

    assert torch.equal(
        _pixels_counted_by_label(labels, torch.ones_like(labels)),
        torch.bincount(labels, minlength=labels.numel() + 1),
    )
    assert torch.equal(
        _pixels_counted_by_label(labels, counted),
        torch.bincount(labels, weights=counted, minlength=labels.numel() + 1).long(),
    )


def test_a_small_region_split_off_by_taken_back_pixels_is_cut_out_only_where_it_mostly_shows_the_background():
    person = a_person_mask()
    person[4:28, 4:20] = 1.0  # the person, 384 pixels
    person[20:24, 21:25] = 1.0  # a hand, 16 pixels, cut off by a column taken back
    person[4:8, 30:34] = 1.0  # a patch of wall, 16 pixels, cut off by a column taken back
    split_by = torch.zeros_like(person)
    split_by[20:24, 20] = 1.0
    split_by[4:8, 29] = 1.0
    mostly_in = torch.zeros_like(person)
    mostly_in[4:8, 30:34] = 1.0  # only the wall shows the background seen there

    cut = regions_cut_out_of(person, 0.2, split_by, mostly_in)

    assert cut[4:8, 30:34].eq(1.0).all(), "the wall is cut out"
    assert cut[20:24, 21:25].eq(0.0).all(), "the hand stays"
    assert cut[4:28, 4:20].eq(0.0).all(), "the person stays"
