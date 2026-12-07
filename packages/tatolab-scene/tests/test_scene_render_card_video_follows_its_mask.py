# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A camera card with a mask shows the video frame its newest mask was found in, so a mask that
arrives after its frame still cuts the person out where the frame shows them."""

from __future__ import annotations

from collections import deque
from pathlib import Path
from typing import Any

import pytest
import tatolab.scene.scene_render
from scene_render_stand_ins import ValueInput, a_scene_render
from tatolab.scene import SceneState
from tatolab.scene.scene_render_card_images import (
    CARD_VIDEO_FRAMES_HELD,
    HeldVideoFrame,
    video_frame_its_mask_was_found_in,
)
from test_scene_render_cards import CardElement, Frame, the_room_with_cards


def held(*timestamps: int) -> "deque[HeldVideoFrame]":
    return deque(HeldVideoFrame(timestamp, 8, 4, f"video-{timestamp}") for timestamp in timestamps)


def test_without_a_mask_the_newest_frame_shows():
    assert video_frame_its_mask_was_found_in(held(10, 20, 30), None) == "video-30"


def test_with_a_mask_the_frame_it_was_found_in_shows():
    assert video_frame_its_mask_was_found_in(held(10, 20, 30), 20) == "video-20"


def test_a_mask_whose_frame_was_not_read_shows_the_frame_nearest_it():
    assert video_frame_its_mask_was_found_in(held(10, 20, 40), 35) == "video-40"
    assert video_frame_its_mask_was_found_in(held(10, 20, 40), 25) == "video-20"
    assert video_frame_its_mask_was_found_in(held(10, 20, 40), 30) == "video-20", "the earlier of two as near"


def test_a_mask_older_than_every_frame_held_shows_the_oldest():
    assert video_frame_its_mask_was_found_in(held(10, 20, 30), 5) == "video-10"


def test_a_mask_newer_than_every_frame_held_shows_the_newest():
    assert video_frame_its_mask_was_found_in(held(10, 20, 30), 35) == "video-30"


def a_render_of(element: CardElement, tmp_path: Path) -> "tuple[Any, Any]":
    each_frame, ctx, states, _, _ = a_scene_render(cards=ValueInput([element]))
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    return each_frame, ctx


def shown(ctx: Any) -> "str | None":
    """The video frame the last draw's card shows, by what was last copied into its texture."""
    return ctx.gpu_full_access.kernels[0].draws[-1]["bindings"]["card_video_0"].copied_from


def test_the_card_shows_the_frame_its_mask_was_found_in_while_newer_frames_arrive(tmp_path: Path):
    element = CardElement("/World/Guest", video=Frame("video-1", timestamp_ns=1))
    each_frame, ctx = a_render_of(element, tmp_path)
    each_frame(ctx)
    assert shown(ctx) == "video-1", "no mask yet: the newest frame"

    element.video.waiting.append(Frame("video-2", timestamp_ns=2))
    element.mask.waiting.append(Frame("mask-1", timestamp_ns=1))
    each_frame(ctx)
    assert shown(ctx) == "video-1", "the mask of frame 1 arrives after frame 2"

    element.video.waiting.append(Frame("video-3", timestamp_ns=3))
    each_frame(ctx)
    element.mask.waiting.append(Frame("mask-3", timestamp_ns=3))
    each_frame(ctx)
    assert shown(ctx) == "video-3"


def test_each_frame_held_stays_as_it_was_copied_while_the_ring_rotates(tmp_path: Path):
    element = CardElement("/World/Guest", mask=Frame("mask-2", timestamp_ns=2))
    each_frame, ctx = a_render_of(element, tmp_path)
    for timestamp in range(CARD_VIDEO_FRAMES_HELD):
        element.video.waiting.append(Frame(f"video-{timestamp}", timestamp_ns=timestamp))
        each_frame(ctx)

    assert shown(ctx) == "video-2", f"the mask's frame, {CARD_VIDEO_FRAMES_HELD - 3} frames on"


def test_a_mask_that_falls_behind_every_frame_held_shows_the_oldest_still_held(tmp_path: Path):
    element = CardElement("/World/Guest", mask=Frame("mask-0", timestamp_ns=0))
    each_frame, ctx = a_render_of(element, tmp_path)
    for timestamp in range(CARD_VIDEO_FRAMES_HELD + 2):
        element.video.waiting.append(Frame(f"video-{timestamp}", timestamp_ns=timestamp))
        each_frame(ctx)

    assert shown(ctx) == "video-2", "frames 0 and 1 have left the ring"


def test_a_refused_copy_does_not_leave_a_frame_held_whose_texture_holds_another(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    monkeypatch.setattr(tatolab.scene.scene_render.log, "warning", lambda _: None)
    element = CardElement("/World/Guest", mask=Frame("mask-0", timestamp_ns=0))
    each_frame, ctx = a_render_of(element, tmp_path)
    for timestamp in range(CARD_VIDEO_FRAMES_HELD):
        element.video.waiting.append(Frame(f"video-{timestamp}", timestamp_ns=timestamp))
        each_frame(ctx)
    element.video.waiting.append(Frame("refused", timestamp_ns=CARD_VIDEO_FRAMES_HELD))
    ctx.gpu_limited_access.refusing = "copy"
    each_frame(ctx)
    assert shown(ctx) == "video-1", "the oldest frame's texture was handed out for the refused copy"

    element.video.waiting.append(Frame("video-next", timestamp_ns=CARD_VIDEO_FRAMES_HELD + 1))
    each_frame(ctx)
    assert shown(ctx) == "video-2"


def test_a_video_of_another_size_forgets_the_frames_of_the_size_before(tmp_path: Path):
    element = CardElement("/World/Guest", video=Frame("small-1", timestamp_ns=1), mask=Frame("mask-1", timestamp_ns=1))
    each_frame, ctx = a_render_of(element, tmp_path)
    each_frame(ctx)
    element.video.waiting.append(Frame("large-2", 16, 8, timestamp_ns=2))
    each_frame(ctx)

    assert shown(ctx) == "large-2", "the mask's frame left with the textures of its size"


def test_a_slot_whose_element_names_another_card_forgets_its_mask(tmp_path: Path):
    element = CardElement("/World/Guest", video=Frame("video-1", timestamp_ns=1), mask=Frame("mask-1", timestamp_ns=1))
    cards = ValueInput([element])
    each_frame, ctx, states, _, _ = a_scene_render(cards=cards)
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    each_frame(ctx)

    cards.value = [element.with_prim("/World/Presenter")]
    element.video.waiting.append(Frame("video-2", timestamp_ns=2))
    each_frame(ctx)
    element.video.waiting.append(Frame("video-3", timestamp_ns=3))
    each_frame(ctx)

    assert shown(ctx) == "video-3", "the Presenter has no mask yet: the newest frame"


def test_a_video_of_another_size_whose_copy_is_refused_shows_no_frame_of_the_size_before(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    monkeypatch.setattr(tatolab.scene.scene_render.log, "warning", lambda _: None)
    element = CardElement("/World/Guest", video=Frame("small-1", timestamp_ns=1))
    each_frame, ctx = a_render_of(element, tmp_path)
    each_frame(ctx)
    element.video.waiting.append(Frame("large-2", 16, 8, timestamp_ns=2))
    ctx.gpu_limited_access.refusing = "copy"
    each_frame(ctx)

    draw = ctx.gpu_full_access.kernels[0].draws[-1]
    assert draw["bindings"]["card_video_0"].width == 1, "the stand-in, not the frame of the size before"
