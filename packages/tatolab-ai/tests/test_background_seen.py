# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A pixel the segmenter is less than sure of is taken back as background where it shows the
colour a still camera saw there as background, and the patch of wall it takes for clothes
beside the person goes with it, while the person stays."""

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
WALL = (0.45, 0.42, 0.30)
SHIRT = (0.85, 0.95, 0.88)


def a_frame(height: int = 32, width: int = 48) -> "tuple[torch.Tensor, torch.Tensor]":
    """A person likelihood of none over an olive wall."""
    return torch.zeros(height, width), torch.tensor(WALL).expand(height, width, 3).clone()


def test_nothing_is_taken_back_before_the_background_there_is_seen():
    seen = BackgroundSeen()
    person, colour = a_frame()
    person[:] = 0.8

    assert not seen.taken_as_background(person, colour, 0.06).any()


def test_a_pixel_less_than_sure_showing_the_background_seen_there_is_taken_back():
    seen = BackgroundSeen()
    seen.taken_as_background(*a_frame(), 0.06)
    person, colour = a_frame()
    person[20:28, 30:40] = 0.8  # wall the segmenter takes for clothes
    person[4:28, 4:20] = PERSON_LIKELIHOOD  # a person in a wall-coloured shirt
    colour[4:28, 4:20] = torch.tensor(WALL) + 0.01

    taken = seen.taken_as_background(person, colour, 0.06)

    assert taken[20:28, 30:40].eq(1.0).all()
    assert taken[4:28, 4:20].eq(0.0).all(), "the segmenter is surer of the person than that"


def test_a_pixel_of_another_colour_than_the_background_seen_there_stays():
    seen = BackgroundSeen()
    seen.taken_as_background(*a_frame(), 0.06)
    person, colour = a_frame()
    person[4:28, 4:20] = 0.8
    colour[4:28, 4:20] = torch.tensor(SHIRT)

    assert not seen.taken_as_background(person, colour, 0.06)[4:28, 4:20].any()


def test_a_tolerance_of_0_takes_nothing_back_but_still_remembers():
    seen = BackgroundSeen()
    seen.taken_as_background(*a_frame(), 0.0)
    person, colour = a_frame()
    person[:] = 0.8

    assert not seen.taken_as_background(person, colour, 0.0).any()
    assert seen.taken_as_background(person, colour, 0.06).all(), "seen while it was off"


def test_only_a_pixel_the_segmenter_is_sure_is_background_is_remembered():
    seen = BackgroundSeen()
    person, colour = a_frame()
    person[:, :24] = BACKGROUND_SEEN_BELOW  # not sure enough
    seen.taken_as_background(person, colour, 0.06)
    person[:] = 0.8

    taken = seen.taken_as_background(person, colour, 0.06)

    assert taken[:, :24].eq(0.0).all()
    assert taken[:, 24:].eq(1.0).all()


def test_the_background_remembered_follows_light_that_changes_slowly():
    seen = BackgroundSeen()
    person, colour = a_frame()
    for step in range(30):
        seen.taken_as_background(person, colour + 0.004 * step, 0.06)
    person[:] = 0.8

    assert seen.taken_as_background(person, colour + 0.004 * 30, 0.06).all()


def test_a_patch_joined_to_the_person_only_through_pixels_taken_back_is_cut_out_whole():
    person = torch.zeros(32, 48)
    person[4:28, 4:20] = PERSON_LIKELIHOOD  # the person
    person[20:28, 20:24] = 0.8  # a strip of wall along the desk edge, taken back
    person[20:28, 24:30] = 0.7  # the rest of the patch, of another colour
    likelihoods = likelihoods_of(person)
    taken = torch.zeros(32, 48)
    taken[20:28, 20:24] = 1.0

    without = body_part_masks_kept_at(likelihoods, 0.2, 32, 48)
    masks = body_part_masks_kept_at(likelihoods, 0.2, 32, 48, taken)

    assert without.person[20:28, 24:30].gt(0.5).all(), "one region with the person"
    assert masks.person[20:28, 20:30].lt(0.5).all()
    assert masks.person[6:26, 6:18].gt(0.5).all(), "the person stays"


def likelihoods_of(person: torch.Tensor) -> torch.Tensor:
    likelihoods = torch.zeros(1, *person.shape, 6)
    likelihoods[0, :, :, BodyPartClass.BACKGROUND] = 1.0 - person
    likelihoods[0, :, :, BodyPartClass.CLOTHES] = person
    return likelihoods


def test_a_hand_cut_off_by_a_band_taken_back_stays():
    person = torch.zeros(32, 48)
    person[4:28, 4:20] = PERSON_LIKELIHOOD  # the body
    person[12:14, 20:40] = PERSON_LIKELIHOOD  # a forearm
    person[10:16, 40:46] = PERSON_LIKELIHOOD  # a hand
    taken = torch.zeros(32, 48)
    taken[12:14, 30:32] = 1.0  # a cuff the colour of the wall, less sure than the rest
    assert PERSON_LIKELIHOOD >= BACKGROUND_TAKEN_BELOW

    masks = body_part_masks_kept_at(likelihoods_of(person), 0.2, 32, 48, taken)

    assert masks.person[11:15, 41:45].gt(0.5).all(), "the hand stays"
    assert masks.person[12:14, 34:40].gt(0.5).all(), "and the forearm up to it"


def test_the_background_remembered_starts_again_at_another_size():
    seen = BackgroundSeen()
    seen.taken_as_background(*a_frame(), 0.06)
    person, colour = a_frame(16, 24)
    person[:] = 0.8

    assert not seen.taken_as_background(person, colour, 0.06).any()
