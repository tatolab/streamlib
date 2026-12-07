# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A region of the person mask much smaller than the largest, apart from it, is cut out."""

from __future__ import annotations

import torch
from tatolab.ai.person_regions import PERSON_REGION_GROWTH_STEPS_BETWEEN_CHECKS, regions_cut_out_of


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


def test_a_region_longer_than_the_growth_steps_between_checks_is_labelled_whole():
    side = PERSON_REGION_GROWTH_STEPS_BETWEEN_CHECKS * 4
    person = a_person_mask(8, side + 8)
    person[2, 2 : side + 2] = 1.0  # a thin arm, one label from end to end
    person[6, 2:4] = 1.0  # a speck, 2 pixels

    cut = regions_cut_out_of(person, 0.1)

    assert cut[2, 2 : side + 2].eq(0.0).all()
    assert cut[6, 2:4].eq(1.0).all()


def test_nothing_is_cut_out_at_a_smallest_kept_of_0_or_from_an_empty_mask():
    person = a_person_mask()
    person[4:28, 4:20] = 1.0
    person[2, 40] = 1.0

    assert not regions_cut_out_of(person, 0.0).any()
    assert not regions_cut_out_of(a_person_mask(), 0.5).any()
