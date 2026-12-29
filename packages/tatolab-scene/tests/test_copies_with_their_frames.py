# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Copies placed from what was found in a video frame are drawn with that frame, at an even pace
however long finding them took, and copies found in no frame a card holds are drawn at once."""

from __future__ import annotations

from collections import Counter
from pathlib import Path

import pytest
from scene_render_stand_ins import ValueInput, a_scene_render
from tatolab.scene.copies_with_their_frames import MOST_WAITED_FOR_A_FRAME_NS, CopiesWithTheirFrames
from tatolab.scene.scene_state import AddedObject, ObjectCopies, SceneState
from test_model_node import SHARD
from test_scene_render_cards import CardElement, Frame, the_room_with_cards

MS = 1_000_000


def boxes(found_at_ns: "int | None", name: str = "Boxes", label_size: float = 0.5) -> ObjectCopies:
    return ObjectCopies(name, bytes(36), label_size=label_size, found_at_ns=found_at_ns)


def shown_at(drawn: CopiesWithTheirFrames, now_ms: float, newest: ObjectCopies, landed_ms: "set[int]") -> "float | None":
    (shown,) = drawn.take_up(int(now_ms * MS), [newest], {each * MS for each in landed_ms})
    return None if shown.found_at_ns is None else shown.found_at_ns / MS


def test_the_stamp_travels_the_scene_wire_with_labels_or_without():
    for copies in (
        ObjectCopies("Boxes", bytes(36)),
        boxes(123),
        ObjectCopies("Boxes", bytes(36), 2, ("car",), 0.3, 456),
        ObjectCopies("Boxes", bytes(36), 2, ("car",), 0.3),
    ):
        assert ObjectCopies.from_packed(copies.packed()) == copies


def test_copies_no_card_holds_the_frame_of_are_drawn_as_they_arrive():
    drawn = CopiesWithTheirFrames()
    assert shown_at(drawn, 0, boxes(None), {1, 2}) is None
    for now in (1000, 1016, 1033):
        assert shown_at(drawn, now, boxes((now - 3) * MS), {900, 940}) == now - 3


def test_an_edit_to_the_copies_shown_is_drawn_at_once():
    drawn = CopiesWithTheirFrames()
    shown_at(drawn, 100, boxes(80 * MS), {80})
    (edited,) = drawn.take_up(116 * MS, [boxes(80 * MS, label_size=2.0)], {80 * MS})
    assert edited.label_size == 2.0


def a_film_drawn(took_ms: "list[int]", ticks: int) -> "list[tuple[float, float]]":
    """What is drawn at each tick, 60 a second, of a film of 25 pictures a second whose `n`th
    picture has its boxes `took_ms[n]` after its stamp: the time, and the stamp of the boxes."""
    drawn, seen = CopiesWithTheirFrames(), []
    for tick in range(ticks):
        now = tick * 1000 / 60
        landed = {n * 40 for n in range(len(took_ms)) if n * 40 + 10 <= now}
        here = [n for n, took in enumerate(took_ms) if n * 40 + took <= now]
        if here:
            shown = shown_at(drawn, now, boxes(here[-1] * 40 * MS), set(sorted(landed)[-8:]))
            assert shown is not None and shown in landed, "the boxes are drawn with a frame that is here"
            seen.append((now, shown))
    return seen


def test_each_frame_and_its_boxes_show_for_two_or_three_ticks_however_long_the_boxes_took():
    """Mental-revert: draw the boxes as they arrive, and frames show for one to four ticks."""
    took_ms = [22 + (n * 7) % 24 for n in range(150)]
    seen = [stamp for now, stamp in a_film_drawn(took_ms, 330) if now > 1500]

    shown_for = Counter(seen)
    whole = [shown_for[stamp] for stamp in sorted(shown_for)[1:-1]]
    assert set(whole) == {2, 3}
    assert sorted(shown_for)[1:-1] == [min(shown_for) + 40 * n for n in range(1, len(whole) + 1)], "none is left out"


def test_a_slow_arrival_is_forgotten_after_a_second():
    took_ms = [25] * 10 + [70] + [25] * 80
    behind = [now - stamp for now, stamp in a_film_drawn(took_ms, 210)]
    assert max(behind[-20:]) < 25 + 40 + 17


def test_copies_whose_frame_never_lands_are_not_waited_for_long():
    drawn = CopiesWithTheirFrames()
    assert shown_at(drawn, 100, boxes(80 * MS), {80}) == 80
    assert shown_at(drawn, 116, boxes(110 * MS), {80, 90}) == 80, "its frame may still land"
    waited = 116 + MOST_WAITED_FOR_A_FRAME_NS / MS
    assert shown_at(drawn, waited, boxes(110 * MS), {80, 90}) == 110


def test_copies_whose_frame_the_card_let_go_of_make_way_for_the_next_at_once():
    drawn = CopiesWithTheirFrames()
    assert shown_at(drawn, 100, boxes(80 * MS), {80}) == 80
    assert shown_at(drawn, 192, boxes(96 * MS), {80, 96}) == 96
    assert shown_at(drawn, 224, boxes(208 * MS), {96, 208}) == 96, "its turn comes 96 ms after its frame"
    assert shown_at(drawn, 240, boxes(208 * MS), {112, 208}) == 208


def test_each_object_waits_for_its_own_frame():
    drawn = CopiesWithTheirFrames()
    drawn.take_up(100 * MS, [boxes(80 * MS), boxes(None, "Dots")], {80 * MS})
    moved = boxes(None, "Dots", 3.0)
    assert drawn.take_up(116 * MS, [boxes(120 * MS), moved], {80 * MS}) == (boxes(80 * MS), moved)


@pytest.fixture
def scene_with_boxes(tmp_path: Path):
    shard = tmp_path / "shard.usda"
    shard.write_text(SHARD)
    room = str(the_room_with_cards(tmp_path))

    def scene(found_at_ns: int) -> SceneState:
        return SceneState(
            room, added=(AddedObject("Boxes", str(shard), None, instanced=True),), copies=(boxes(found_at_ns),)
        )

    return scene


def test_the_card_shows_the_frame_the_boxes_drawn_were_found_in(scene_with_boxes):
    """Mental-revert: show the newest frame, and the boxes of frame 1 are drawn on frame 2."""
    element = CardElement("/World/Guest", video=Frame("video-1", timestamp_ns=1))
    each_frame, ctx, states, _, _ = a_scene_render(cards=ValueInput([element]))

    def shown() -> "str | None":
        return ctx.gpu_full_access.kernels[0].draws[-1]["bindings"]["card_video_0"].copied_from

    states.waiting.append(scene_with_boxes(1))
    each_frame(ctx)
    element.video.waiting.append(Frame("video-2", timestamp_ns=2))
    each_frame(ctx)
    assert shown() == "video-1", "the boxes drawn are frame 1's"

    states.waiting.append(scene_with_boxes(2))
    each_frame(ctx)
    assert shown() == "video-2"
    element.video.waiting.append(Frame("video-3", timestamp_ns=3))
    each_frame(ctx)
    assert shown() == "video-2"
