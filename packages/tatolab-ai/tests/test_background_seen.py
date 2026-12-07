# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A pixel the segmenter is less than sure of is taken back as background where it shows the
colour a still camera saw there as background, and the patch of wall it takes for clothes
beside the person goes with it, while the person, their hands included, stays."""

from __future__ import annotations

import torch
from tatolab.ai.background_seen import (
    BACKGROUND_SEEN_BELOW,
    BACKGROUND_TAKEN_BELOW,
    BackgroundSeen,
)
from tatolab.ai.body_part_values import BodyPartClass
from tatolab.ai.person_regions import body_part_masks_kept_at

#: How sure the multi-class selfie segmenter is of all of a person but their edge.
PERSON_LIKELIHOOD = 0.98
#: How sure it is of a person's soft edge.
EDGE_LIKELIHOOD = 0.8
WALL = (0.45, 0.42, 0.30)
SHIRT = (0.85, 0.95, 0.88)


def a_frame(height: int = 32, width: int = 48) -> "tuple[torch.Tensor, torch.Tensor]":
    """A person likelihood of none over an olive wall."""
    return torch.zeros(height, width), torch.tensor(WALL).expand(height, width, 3).clone()


def test_no_background_shows_before_it_is_seen():
    person, colour = a_frame()
    person[:] = 0.8

    assert not BackgroundSeen().background_shown_in(person, colour, 0.06).any()


def test_a_pixel_showing_the_colour_seen_there_as_background_shows_it():
    seen = BackgroundSeen()
    seen.background_shown_in(*a_frame(), 0.06)
    person, colour = a_frame()
    person[:] = 0.8
    colour[4:28, 4:20] = torch.tensor(SHIRT)
    colour[20:28, 30:40] += 0.03

    shown = seen.background_shown_in(person, colour, 0.06)

    assert shown[20:28, 30:40].eq(1.0).all()
    assert shown[4:28, 4:20].eq(0.0).all(), "another colour"


def test_a_tolerance_of_0_shows_nothing_but_still_remembers():
    seen = BackgroundSeen()
    seen.background_shown_in(*a_frame(), 0.0)
    person, colour = a_frame()
    person[:] = 0.8

    assert not seen.background_shown_in(person, colour, 0.0).any()
    assert seen.background_shown_in(person, colour, 0.06).all(), "seen while it was off"


def test_only_a_pixel_the_segmenter_is_sure_is_background_is_remembered():
    seen = BackgroundSeen()
    person, colour = a_frame()
    person[:, :24] = BACKGROUND_SEEN_BELOW  # not sure enough
    seen.background_shown_in(person, colour, 0.06)
    person[:] = 0.8

    shown = seen.background_shown_in(person, colour, 0.06)

    assert shown[:, :24].eq(0.0).all()
    assert shown[:, 24:].eq(1.0).all()


def test_the_background_remembered_follows_light_that_changes_slowly():
    seen = BackgroundSeen()
    person, colour = a_frame()
    for step in range(30):
        seen.background_shown_in(person, colour + 0.004 * step, 0.06)
    person[:] = 0.8

    assert seen.background_shown_in(person, colour + 0.004 * 30, 0.06).all()


def test_the_background_remembered_starts_again_at_another_size():
    seen = BackgroundSeen()
    seen.background_shown_in(*a_frame(), 0.06)
    person, colour = a_frame(16, 24)
    person[:] = 0.8

    assert not seen.background_shown_in(person, colour, 0.06).any()


def likelihoods_of(person: torch.Tensor) -> torch.Tensor:
    likelihoods = torch.zeros(1, *person.shape, 6)
    likelihoods[0, :, :, BodyPartClass.BACKGROUND] = 1.0 - person
    likelihoods[0, :, :, BodyPartClass.CLOTHES] = person
    return likelihoods


def with_a_soft_edge(person: torch.Tensor, rows: slice, columns: slice) -> None:
    """Lay a part of the person over `rows` and `columns`, sure inside and soft at its edge."""
    person[rows, columns] = torch.maximum(person[rows, columns], torch.tensor(EDGE_LIKELIHOOD))
    inner_rows = slice(rows.start + 1, rows.stop - 1)
    inner_columns = slice(columns.start + 1, columns.stop - 1)
    person[inner_rows, inner_columns] = PERSON_LIKELIHOOD


def test_a_person_the_colour_of_the_wall_stays_where_the_segmenter_is_sure_of_them():
    person = torch.zeros(32, 48)
    person[4:28, 4:20] = PERSON_LIKELIHOOD
    shown = torch.zeros(32, 48)
    shown[4:28, 4:20] = 1.0  # a shirt the colour of the wall
    assert PERSON_LIKELIHOOD >= BACKGROUND_TAKEN_BELOW

    masks = body_part_masks_kept_at(likelihoods_of(person), 0.2, 32, 48, shown)

    assert masks.person[5:27, 5:19].gt(0.5).all()


def test_a_patch_joined_to_the_person_only_through_pixels_taken_back_is_cut_out_whole():
    person = torch.zeros(32, 48)
    person[4:28, 4:20] = PERSON_LIKELIHOOD  # the person
    person[20:28, 20:24] = 0.8  # a strip of wall along the desk edge, taken back
    person[20:28, 24:30] = PERSON_LIKELIHOOD  # the rest of the patch, which it is sure of
    shown = torch.zeros(32, 48)
    shown[20:28, 20:30] = 1.0

    without = body_part_masks_kept_at(likelihoods_of(person), 0.2, 32, 48)
    masks = body_part_masks_kept_at(likelihoods_of(person), 0.2, 32, 48, shown)

    assert without.person[20:28, 24:30].gt(0.5).all(), "one region with the person"
    assert masks.person[20:28, 20:30].lt(0.5).all()
    assert masks.person[6:26, 6:18].gt(0.5).all(), "the person stays"


def test_a_hand_cut_off_by_a_band_taken_back_stays():
    person = torch.zeros(32, 48)
    with_a_soft_edge(person, slice(4, 28), slice(4, 20))  # the body
    with_a_soft_edge(person, slice(11, 15), slice(19, 41))  # a forearm
    with_a_soft_edge(person, slice(9, 17), slice(40, 47))  # a hand
    person[11:15, 36:38] = 0.9  # a cuff the colour of the wall, less sure than the rest
    shown = torch.zeros(32, 48)
    shown[11:15, 36:38] = 1.0
    assert 0.9 < BACKGROUND_TAKEN_BELOW

    masks = body_part_masks_kept_at(likelihoods_of(person), 0.2, 32, 48, shown)

    assert masks.person[10:16, 41:46].gt(0.5).all(), "the hand stays"
    assert masks.person[12:14, 38:41].gt(0.5).all(), "and the forearm beyond the cuff"
    assert masks.person[12:14, 21:35].gt(0.5).all(), "and before it"


def test_a_small_patch_beside_wall_taken_back_that_it_never_took_for_the_person_is_cut_out():
    person = torch.zeros(32, 48)
    person[4:28, 4:20] = PERSON_LIKELIHOOD  # the person
    person[14:17, 34:37] = PERSON_LIKELIHOOD  # a speck the colour of nothing seen there
    shown = torch.ones(32, 48)
    shown[4:28, 4:20] = 0.0
    shown[14:17, 34:37] = 0.0  # all around it, the wall remembered, which it is sure of

    masks = body_part_masks_kept_at(likelihoods_of(person), 0.2, 32, 48, shown)

    assert masks.person[14:17, 34:37].lt(0.5).all()
    assert masks.person[6:26, 6:18].gt(0.5).all(), "the person stays"
