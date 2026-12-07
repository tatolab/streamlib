# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A camera card with a mask shows the video frame its newest mask was found in, so a mask that
arrives after its frame still cuts the person out where the frame shows them."""

from __future__ import annotations

from collections import deque
from pathlib import Path
from typing import Any

from scene_render_stand_ins import ValueInput, a_scene_render
from tatolab.scene import SceneState
from tatolab.scene.scene_render import CARD_VIDEO_FRAMES_HELD, video_found_in
from test_scene_render_cards import CardElement, Frame, the_room_with_cards


def held(*timestamps: int) -> "deque[tuple[int, Any]]":
    return deque((timestamp, f"video-{timestamp}") for timestamp in timestamps)


def test_without_a_mask_the_newest_frame_shows():
    assert video_found_in(held(10, 20, 30), None) == "video-30"


def test_with_a_mask_the_frame_it_was_found_in_shows():
    assert video_found_in(held(10, 20, 30), 20) == "video-20"


def test_a_mask_whose_frame_was_not_read_shows_the_newest_frame_before_it():
    assert video_found_in(held(10, 20, 40), 30) == "video-20"


def test_a_mask_older_than_every_frame_held_shows_the_oldest():
    assert video_found_in(held(10, 20, 30), 5) == "video-10"


def test_a_mask_newer_than_every_frame_held_shows_the_newest():
    assert video_found_in(held(10, 20, 30), 35) == "video-30"


def drawn_video(ctx: Any) -> Any:
    return ctx.gpu_full_access.kernels[0].draws[-1]["bindings"]["card_video_0"]


def test_the_card_shows_the_frame_its_mask_was_found_in_while_newer_frames_arrive(tmp_path: Path):
    element = CardElement("/World/Guest", video=Frame("video-1", timestamp_ns=1))
    each_frame, ctx, states, _, _ = a_scene_render(cards=ValueInput([element]))
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    each_frame(ctx)
    copied = dict(ctx.gpu_limited_access.copies)
    assert drawn_video(ctx) is copied["video-1"], "no mask yet: the newest frame"

    element.video.waiting.append(Frame("video-2", timestamp_ns=2))
    element.mask.waiting.append(Frame("mask-1", timestamp_ns=1))
    each_frame(ctx)
    assert drawn_video(ctx) is copied["video-1"], "the mask of frame 1 arrives after frame 2"

    element.video.waiting.append(Frame("video-3", timestamp_ns=3))
    each_frame(ctx)
    element.mask.waiting.append(Frame("mask-3", timestamp_ns=3))
    each_frame(ctx)
    assert drawn_video(ctx) is dict(ctx.gpu_limited_access.copies)["video-3"]


def test_a_card_keeps_as_many_frames_as_its_video_ring_rotates_through(tmp_path: Path):
    element = CardElement("/World/Guest", mask=Frame("mask-0", timestamp_ns=0))
    each_frame, ctx, states, _, _ = a_scene_render(cards=ValueInput([element]))
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    for timestamp in range(CARD_VIDEO_FRAMES_HELD + 2):
        element.video.waiting.append(Frame(f"video-{timestamp}", timestamp_ns=timestamp))
        each_frame(ctx)

    copied = dict(ctx.gpu_limited_access.copies)
    assert drawn_video(ctx) is copied["video-2"], "frames 0 and 1 have left the ring; the oldest held shows"


def test_a_slot_whose_element_names_another_card_forgets_its_mask(tmp_path: Path):
    element = CardElement("/World/Guest", video=Frame("video-1", timestamp_ns=1), mask=Frame("mask-1", timestamp_ns=1))
    cards = ValueInput([element])
    each_frame, ctx, states, _, _ = a_scene_render(cards=cards)
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    each_frame(ctx)

    cards.value = [element.with_prim("/World/Presenter")]
    element.video.waiting.append(Frame("video-2", timestamp_ns=2))
    each_frame(ctx)

    assert drawn_video(ctx) is dict(ctx.gpu_limited_access.copies)["video-2"], "the Presenter has no mask yet"
