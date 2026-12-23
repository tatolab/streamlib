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
from scene_render_frame_program_stand_in import FrameDroppedStandIn, FrameStandIn
from scene_render_stand_ins import GpuStandIn, ValueInput, a_scene_render
from tatolab.scene import SceneState
from tatolab.scene.scene_render_card_images import (
    CARD_VIDEO_FRAMES_HELD,
    CardImages,
    HeldVideoFrame,
    video_frame_its_mask_was_found_in,
)
from tatolab.sdk import FrameProgramRefused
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


def test_a_video_frame_the_gpu_still_writes_shows_once_it_is_finished_though_none_follows(tmp_path: Path):
    """Mental-revert: name each frame once, and the card keeps the frame before for as long as
    its video sends nothing newer."""
    element = CardElement("/World/Guest", video=Frame("video-1", timestamp_ns=1))
    each_frame, ctx = a_render_of(element, tmp_path)
    each_frame(ctx)
    still_written = ctx.gpu_limited_access.frames_still_written

    still_written.add("video-2")
    element.video.waiting.append(Frame("video-2", timestamp_ns=2))
    each_frame(ctx)
    each_frame(ctx)
    assert shown(ctx) == "video-1", "the frame before, while the GPU still writes the newest"

    still_written.clear()
    each_frame(ctx)
    assert shown(ctx) == "video-2"


def test_a_copy_of_the_frame_before_never_stands_for_the_frame_named(tmp_path: Path):
    """The GPU holds back video 20 as it is named, so its import reads video 10 again, and video
    24 is finished before 20 is named again. Mental-revert: keep the copy under the time of video
    20, and the mask found in video 20 cuts out video 10."""
    element = CardElement("/World/Guest", video=Frame("video-10", timestamp_ns=10))
    each_frame, ctx = a_render_of(element, tmp_path)
    each_frame(ctx)
    ctx.gpu_limited_access.frames_still_written.add("video-20")
    element.video.waiting.append(Frame("video-20", timestamp_ns=20))
    each_frame(ctx)
    assert shown(ctx) == "video-10"

    ctx.gpu_limited_access.frames_still_written.clear()
    element.video.waiting.append(Frame("video-24", timestamp_ns=24))
    each_frame(ctx)
    element.mask.waiting.append(Frame("mask-20", timestamp_ns=20))
    each_frame(ctx)
    assert shown(ctx) == "video-24", "video 20 was never read, and 24 is nearer it than 10"


def test_a_frame_read_as_a_newer_one_is_named_is_stamped_with_its_own_time(tmp_path: Path):
    """Video 20 is finished as video 30 is named, so the import reads 20 then. Mental-revert:
    stamp it 30, and the mask found in video 30 cuts out video 20."""
    element = CardElement("/World/Guest", video=Frame("video-10", timestamp_ns=10))
    each_frame, ctx = a_render_of(element, tmp_path)
    each_frame(ctx)
    still_written = ctx.gpu_limited_access.frames_still_written
    still_written.add("video-20")
    element.video.waiting.append(Frame("video-20", timestamp_ns=20))
    each_frame(ctx)
    still_written.clear()
    still_written.add("video-30")
    element.video.waiting.append(Frame("video-30", timestamp_ns=30))
    each_frame(ctx)
    assert shown(ctx) == "video-20"

    still_written.clear()
    each_frame(ctx)
    for timestamp in (20, 30):
        element.mask.waiting.append(Frame(f"mask-{timestamp}", timestamp_ns=timestamp))
        each_frame(ctx)
        assert shown(ctx) == f"video-{timestamp}"


def test_the_frames_held_outlast_a_gpu_that_falls_behind(tmp_path: Path):
    """Mental-revert: hold each copy of the frame before in a texture of its own, and they push
    out the frames a late mask was found in."""
    element = CardElement("/World/Guest", video=Frame("video-1", timestamp_ns=1))
    each_frame, ctx = a_render_of(element, tmp_path)
    each_frame(ctx)
    element.video.waiting.append(Frame("video-2", timestamp_ns=2))
    each_frame(ctx)
    ctx.gpu_limited_access.frames_still_written.add("video-3")
    element.video.waiting.append(Frame("video-3", timestamp_ns=3))
    for _ in range(CARD_VIDEO_FRAMES_HELD + 1):
        each_frame(ctx)

    element.mask.waiting.append(Frame("mask-1", timestamp_ns=1))
    each_frame(ctx)
    assert shown(ctx) == "video-1"


@pytest.mark.parametrize("on_another_card", [False, True])
def test_a_frame_arriving_as_the_budget_drops_the_tick_shows_though_none_follows(tmp_path: Path, on_another_card: bool):
    """Mental-revert: put back only the frame awaited before, and the card keeps video 1; forget
    another card's frames within the landing put back, and that card shows nothing."""
    first = CardElement("/World/Guest", video=Frame("video-1", timestamp_ns=1))
    cards = ValueInput([first])
    each_frame, ctx, states, _, _ = a_scene_render(cards=cards)
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    each_frame(ctx)

    if on_another_card:
        cards.value = [first.with_prim("/World/Presenter")]
    first.video.waiting.append(Frame("video-2", timestamp_ns=2))
    ctx.gpu_limited_access.refusing = "past the budget"
    with pytest.raises(FrameDroppedStandIn):
        each_frame(ctx)
    each_frame(ctx)
    assert shown(ctx) == "video-2"


def test_a_frame_arriving_as_the_engine_refuses_the_tick_is_not_named_again(tmp_path: Path):
    """Mental-revert: name it again whatever failed, and a frame the engine refuses to import is
    refused in every tick until a newer one arrives."""
    element = CardElement("/World/Guest", video=Frame("video-1", timestamp_ns=1))
    each_frame, ctx = a_render_of(element, tmp_path)
    each_frame(ctx)
    element.video.waiting.append(Frame("video-2", timestamp_ns=2))
    ctx.gpu_limited_access.refusing = "batch"
    with pytest.raises(FrameProgramRefused):
        each_frame(ctx)
    each_frame(ctx)
    assert shown(ctx) == "video-1"


def test_a_frame_named_again_after_a_dropped_tick_is_let_go_once_the_engine_refuses_it(tmp_path: Path):
    """Mental-revert: put back the frame awaited as it stood, and a frame the engine refuses after
    a dropped tick is named in every tick until a newer one arrives."""
    element = CardElement("/World/Guest", video=Frame("video-1", timestamp_ns=1))
    each_frame, ctx = a_render_of(element, tmp_path)
    each_frame(ctx)
    element.video.waiting.append(Frame("video-2", timestamp_ns=2))
    ctx.gpu_limited_access.refusing = "past the budget"
    with pytest.raises(FrameDroppedStandIn):
        each_frame(ctx)
    ctx.gpu_limited_access.refusing = "batch"
    with pytest.raises(FrameProgramRefused):
        each_frame(ctx)
    each_frame(ctx)
    assert shown(ctx) == "video-1"


def test_a_landing_whose_import_read_nothing_raises():
    """Mental-revert: take the frame named for the one read, and an import that never reads leaves
    each texture under the time of a frame it does not hold."""
    card_images = CardImages()
    card_images.land(GpuStandIn(), [CardElement("/World/Guest", video=Frame("video-1"))])
    with pytest.raises(RuntimeError, match="card 0 video"):
        card_images.landed(lambda imported: None)


def test_a_frame_of_a_runtime_that_does_not_say_what_it_read_read_the_frame_named(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    """Mental-revert: ask every frame what it read, and each one with a card fails on a runtime
    older than this package."""
    monkeypatch.delattr(FrameStandIn, "surface_id_read_by")
    element = CardElement("/World/Guest", video=Frame("video-1", timestamp_ns=1))
    each_frame, ctx = a_render_of(element, tmp_path)
    each_frame(ctx)
    element.video.waiting.append(Frame("video-2", timestamp_ns=2))
    each_frame(ctx)
    assert shown(ctx) == "video-2"


def test_a_mask_the_gpu_still_writes_lands_once_it_is_finished(tmp_path: Path):
    element = CardElement(
        "/World/Guest", video=Frame("video-1", timestamp_ns=1), mask=Frame("mask-1", timestamp_ns=1)
    )
    each_frame, ctx = a_render_of(element, tmp_path)
    each_frame(ctx)
    still_written = ctx.gpu_limited_access.frames_still_written
    still_written.add("mask-2")
    element.video.waiting.append(Frame("video-2", timestamp_ns=2))
    element.mask.waiting.append(Frame("mask-2", timestamp_ns=2))
    each_frame(ctx)

    def mask_shown() -> "str | None":
        return ctx.gpu_full_access.kernels[0].draws[-1]["bindings"]["card_mask_0"].copied_from

    assert mask_shown() == "mask-1"
    still_written.clear()
    each_frame(ctx)
    assert (mask_shown(), shown(ctx)) == ("mask-2", "video-2")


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


