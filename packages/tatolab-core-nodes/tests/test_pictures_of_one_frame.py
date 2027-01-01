# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A picture is drawn with what other nodes found in it, by the time each is stamped with: one whose
motion is late waits, one that never gets any is passed over, and what stops arriving is waited for
no more."""

from __future__ import annotations

import gc
import weakref
from types import SimpleNamespace
from typing import Any

from core_nodes._pictures_of_one_frame import MOST_PICTURES_HELD, PICTURES_BEFORE_IT_STOPPED, PicturesOfOneFrame

WAITED_FOR = ("motion", "mask")


class Brought:
    """What an input brings, made at `timestamp_ns`, whose letting go of can be seen."""

    def __init__(self, timestamp_ns: int) -> None:
        self.timestamp_ns = timestamp_ns


def made_at(time: int) -> Any:
    return SimpleNamespace(timestamp_ns=time)


def pictures_waiting_for_their_motion() -> PicturesOfOneFrame:
    pictures = PicturesOfOneFrame(("motion",), ("mask",))
    pictures.arrived(made_at(0), {"motion": made_at(0)})
    pictures.drawn(pictures.next_to_draw(WAITED_FOR)[0])
    return pictures


def drawn_next(pictures: PicturesOfOneFrame) -> "tuple[int, dict[str, int | None]] | None":
    """When the next picture drawn and what goes with it were made."""
    found = pictures.next_to_draw(WAITED_FOR)
    if found is None:
        return None
    picture, companions = found
    pictures.drawn(picture)
    return picture.timestamp_ns, {
        name: None if texture is None else texture.timestamp_ns for name, texture in companions.items()
    }


def test_with_no_motion_every_picture_is_drawn_at_once():
    pictures = PicturesOfOneFrame(("motion",), ("mask",))
    for time in range(3):
        pictures.arrived(made_at(time), {"motion": None})
        assert drawn_next(pictures) == (time, {"motion": None, "mask": None})


def test_a_picture_waits_for_its_own_motion():
    pictures = pictures_waiting_for_their_motion()
    pictures.arrived(made_at(1), {})
    assert drawn_next(pictures) is None
    pictures.arrived(made_at(2), {"motion": made_at(1)})
    assert drawn_next(pictures) == (1, {"motion": 1, "mask": None})
    assert drawn_next(pictures) is None


def test_a_motion_later_than_the_first_pictures_is_waited_for_once_it_arrives():
    pictures = PicturesOfOneFrame(("motion",), ("mask",))
    for time in range(3):
        pictures.arrived(made_at(time), {})
        assert drawn_next(pictures) is not None
    pictures.arrived(None, {"motion": made_at(1)})
    pictures.arrived(made_at(3), {})
    assert drawn_next(pictures) is None


def test_a_picture_that_never_gets_its_motion_is_passed_over_and_counted():
    pictures = pictures_waiting_for_their_motion()
    for time in (1, 2, 3):
        pictures.arrived(made_at(time), {})
    pictures.arrived(None, {"motion": made_at(3)})
    assert pictures.pictures_spanned("motion", 3) == 3
    assert drawn_next(pictures) == (3, {"motion": 3, "mask": None})


def test_a_motion_spans_the_pictures_since_the_one_before_it_whichever_were_drawn():
    pictures = PicturesOfOneFrame(("motion", "depth"), ())
    pictures.arrived(made_at(1), {"motion": made_at(1), "depth": made_at(1)})
    pictures.drawn(pictures.next_to_draw(("motion", "depth"))[0])
    pictures.arrived(made_at(2), {"motion": made_at(2)})
    assert pictures.next_to_draw(("motion", "depth")) is None
    pictures.arrived(made_at(3), {"motion": made_at(3), "depth": made_at(3)})
    picture, _ = pictures.next_to_draw(("motion", "depth"))
    assert picture.timestamp_ns == 3
    assert pictures.pictures_spanned("motion", 3) == 1, "its motion is measured from the second picture"


def test_what_arrives_while_no_picture_does_is_held_no_longer_than_the_most():
    pictures = pictures_waiting_for_their_motion()
    arrived = [Brought(time) for time in range(1, 50)]
    held = [weakref.ref(each) for each in arrived]
    while arrived:
        pictures.arrived(None, {"motion": arrived.pop(0)})
    gc.collect()
    assert [each() is not None for each in held] == [False] * (49 - MOST_PICTURES_HELD) + [True] * MOST_PICTURES_HELD
    pictures.arrived(made_at(49), {})
    assert drawn_next(pictures) == (49, {"motion": 49, "mask": None})


def test_a_mask_of_each_picture_that_stops_goes_with_no_other_and_a_still_one_after_it_does():
    pictures = PicturesOfOneFrame(("motion",), ("mask",))
    pictures.arrived(made_at(0), {"mask": made_at(0)})
    assert drawn_next(pictures) == (0, {"motion": None, "mask": 0})
    for time in range(1, PICTURES_BEFORE_IT_STOPPED + 3):
        pictures.arrived(made_at(time), {})
    drawn = drawn_next(pictures)
    assert drawn is not None and drawn[1]["mask"] is None
    pictures.arrived(None, {"mask": made_at(10**9)})
    drawn = drawn_next(pictures)
    assert drawn is not None and drawn[1]["mask"] == 10**9


def test_no_more_pictures_are_held_than_the_most():
    pictures = pictures_waiting_for_their_motion()
    for time in range(1, MOST_PICTURES_HELD + 3):
        pictures.arrived(made_at(time), {})
    pictures.arrived(None, {"motion": made_at(1)})
    assert drawn_next(pictures) is None, "the first was let go of"
    pictures.arrived(None, {"motion": made_at(3)})
    assert drawn_next(pictures) == (3, {"motion": 3, "mask": None})


def test_a_motion_that_stops_or_is_of_no_picture_is_waited_for_no_more():
    for stamped in (None, 10**9):
        pictures = pictures_waiting_for_their_motion()
        drawn = []
        for time in range(1, PICTURES_BEFORE_IT_STOPPED + 3):
            pictures.arrived(made_at(time), {"motion": None if stamped is None else made_at(stamped)})
            drawn.append(drawn_next(pictures))
        assert drawn[0] is None
        assert drawn[-1] is not None and drawn[-1][1] == {"motion": None, "mask": None}


def test_a_still_mask_goes_with_every_picture_and_one_of_each_picture_with_its_own():
    pictures = PicturesOfOneFrame(("motion",), ("mask",))
    pictures.arrived(made_at(1), {"mask": made_at(100)})
    assert drawn_next(pictures) == (1, {"motion": None, "mask": 100})
    pictures.arrived(made_at(2), {})
    assert drawn_next(pictures) == (2, {"motion": None, "mask": 100})
    pictures.arrived(None, {"mask": made_at(2)})
    pictures.arrived(made_at(3), {})
    assert drawn_next(pictures) is None, "it is of one picture after all, and waited for"
    pictures.arrived(None, {"mask": made_at(3)})
    assert drawn_next(pictures) == (3, {"motion": None, "mask": 3})


def test_a_picture_that_cannot_be_drawn_is_not_tried_again_nor_the_still_mask_that_went_with_it():
    pictures = PicturesOfOneFrame(("motion",), ("mask",))
    pictures.arrived(made_at(1), {"mask": made_at(100)})
    picture, _ = pictures.next_to_draw(WAITED_FOR)
    assert pictures.next_to_draw(WAITED_FOR) is not None, "waiting until it is drawn"
    pictures.cannot_be_drawn(picture)
    assert pictures.next_to_draw(WAITED_FOR) is None
    pictures.arrived(made_at(2), {})
    assert drawn_next(pictures) == (2, {"motion": None, "mask": None})
