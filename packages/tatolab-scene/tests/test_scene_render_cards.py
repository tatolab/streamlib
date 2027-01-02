# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene Render node's `cards`: each element binds a camera card's video, mask and depth
images to an image slot, maps the card it names to that slot, and warns of an element it cannot
draw."""

from __future__ import annotations

import struct
from pathlib import Path
from typing import Any

import pytest
import tatolab.scene.scene_render
from scene_render_frame_program_stand_in import FrameDroppedStandIn
from scene_render_stand_ins import (
    EditorViewInputs,
    GpuStandIn,
    ValueInput,
    a_camera_at,
    a_scene_render,
)
from tatolab.scene import SceneRender, SceneState
from tatolab.scene.scene_render_card_images import CARD_VIDEO_FRAMES_HELD, CardImages
from tatolab.scene.scene_render_card_slots import CARD_IMAGE_SLOTS, card_binding_names, pack_card_slots
from tatolab.scene.scene_render_shaders import SCENE_RENDER_PUSH_CONSTANT_FORMAT

A_ROOM_WITH_TWO_CAMERA_CARDS_USDA = """#usda 1.0
(
    upAxis = "Y"
)

def Xform "World"
{
    def Mesh "Floor"
    {
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
        point3f[] points = [(-1, 0, -1), (1, 0, -1), (1, 0, 1), (-1, 0, 1)]
    }

    def CameraCard "Presenter"
    {
    }

    def CameraCard "Guest"
    {
    }
}
"""


class Frame:
    def __init__(self, surface_id: str, width: int = 8, height: int = 4, timestamp_ns: int = 0) -> None:
        self.surface_id, self.width, self.height = surface_id, width, height
        self.timestamp_ns = timestamp_ns


class FramesArriving:
    """A card element's image pin: each read hands on the newest frame, once."""

    def __init__(self, *frames: Frame) -> None:
        self.waiting = list(frames)
        self.links = ["camera.video"]

    def inbound_link_names(self) -> "list[str]":
        return self.links

    def read(self) -> "Frame | None":
        return self.waiting.pop(0) if self.waiting else None


class CardElement:
    def __init__(self, prim: str, video: "Frame | None" = None, mask: "Frame | None" = None) -> None:
        self.prim = prim
        self.video = FramesArriving(*([video] if video else []))
        self.mask = FramesArriving(*([mask] if mask else []))
        self.depth = FramesArriving()

    def with_prim(self, prim: str) -> "CardElement":
        """This element, its pins as they are, naming `prim` instead."""
        renamed = CardElement(prim)
        renamed.video, renamed.mask, renamed.depth = self.video, self.mask, self.depth
        return renamed


def the_room_with_cards(tmp_path: Path) -> Path:
    room = tmp_path / "cards.usda"
    room.write_text(A_ROOM_WITH_TWO_CAMERA_CARDS_USDA)
    return room


def card_slots_drawn(draw: "dict[str, Any]") -> "tuple[int, int]":
    unpacked = struct.unpack(SCENE_RENDER_PUSH_CONSTANT_FORMAT, draw["push_constants"])
    return unpacked[-2], unpacked[-1]


def test_each_camera_card_maps_to_the_slot_it_draws_from_plus_one_a_byte_each():
    assert pack_card_slots({}) == (0, 0)
    assert pack_card_slots({1: 0, 3: 2, 8: 3}) == (1 | 3 << 16, 4 << 24)
    assert pack_card_slots({0: 0, 9: 1, 2: CARD_IMAGE_SLOTS}) == (0, 0), "out of range is not drawn"


def test_a_card_element_with_a_video_binds_its_frames_and_maps_the_card_it_names(tmp_path: Path):
    cards = ValueInput(
        [
            CardElement("/World/Guest", video=Frame("guest-video"), mask=Frame("guest-mask")),
            CardElement("/World/Presenter"),
        ]
    )
    each_frame, ctx, states, _, _ = a_scene_render(cards=cards)
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    each_frame(ctx)

    color_kernel, depth_kernel, _ = ctx.gpu_full_access.kernels[:3]
    draw = color_kernel.draws[0]
    copied = dict(ctx.gpu_limited_access.copies)
    assert draw["bindings"]["card_video_0"] is copied["guest-video"]
    assert draw["bindings"]["card_mask_0"] is copied["guest-mask"]
    assert draw["bindings"]["card_video_1"].width == 1, "a slot with no video binds the stand-in"
    assert card_slots_drawn(draw) == (1 << 8, 0), "the Guest, card 2, draws from slot 0; the Presenter not at all"
    assert card_slots_drawn(depth_kernel.draws[0]) == card_slots_drawn(draw)

    each_frame(ctx)
    assert card_slots_drawn(color_kernel.draws[-1]) == (1 << 8, 0), "the last video stays bound"
    assert color_kernel.draws[-1]["bindings"]["card_video_0"] is copied["guest-video"]


def test_a_cards_frames_are_copied_in_ahead_of_the_passes_in_the_frames_one_batch(tmp_path: Path):
    cards = ValueInput([CardElement("/World/Guest", video=Frame("guest-video"), mask=Frame("guest-mask"))])
    each_frame, ctx, states, _, _ = a_scene_render(cards=cards)
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    each_frame(ctx)

    assert len(ctx.gpu_limited_access.batches) == 1, "the copies ride in the frame's one batch"
    gpu = ctx.gpu_limited_access
    copied = [source for source, _ in gpu.copies if source not in gpu.pixel_buffers]
    assert copied[:2] == ["guest-video", "guest-mask"], "the cards' frames are copied in first"
    assert copied[-1] != "guest-video", "and the depth picture is copied out last"


@pytest.mark.parametrize(
    ("refusing", "raised", "shown_after"),
    [
        ("batch", RuntimeError, "video-1"),
        # A dropped frame's picture is copied in by the frame after it.
        ("pool r32_float", FrameDroppedStandIn, "video-2"),
        ("past the budget", FrameDroppedStandIn, "video-2"),
    ],
    ids=["the batch", "every slot of the depth picture's ring held", "two frames on the GPU already"],
)
def test_a_frame_that_fails_after_its_landing_leaves_no_card_frame_held_whose_texture_missed_its_copy(
    tmp_path: Path, refusing: str, raised: "type[BaseException]", shown_after: str
):
    video = Frame("video-1")
    cards = ValueInput([CardElement("/World/Guest", video=video)])
    each_frame, ctx, states, _, _ = a_scene_render(cards=cards)
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    each_frame(ctx)
    color_kernel = ctx.gpu_full_access.kernels[0]
    shown_first = color_kernel.draws[-1]["bindings"]["card_video_0"]
    assert shown_first.copied_from == "video-1"

    cards.value = [CardElement("/World/Guest", video=Frame("video-2"))]
    ctx.gpu_limited_access.refusing = refusing
    with pytest.raises(raised):
        each_frame(ctx)
    cards.value = [CardElement("/World/Guest")]
    each_frame(ctx)

    shown = color_kernel.draws[-1]["bindings"]["card_video_0"]
    assert shown.copied_from == shown_after, "a texture that never received its copy is not shown"
    assert (shown is shown_first) == (shown_after == "video-1")


def test_a_frame_whose_targets_are_refused_after_its_landing_leaves_no_card_frame_held_whose_texture_missed_its_copy(
    tmp_path: Path,
):
    cards = ValueInput([CardElement("/World/Guest", video=Frame("video-1"))])
    width = ValueInput(64)
    each_frame, ctx, states, _, _ = a_scene_render(cards=cards, width=width)
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    each_frame(ctx)
    color_kernel = ctx.gpu_full_access.kernels[0]
    shown_first = color_kernel.draws[-1]["bindings"]["card_video_0"]
    assert shown_first.copied_from == "video-1"

    # A new size whose depth attachment the GPU refuses: the frame draws nothing.
    cards.value = [CardElement("/World/Guest", video=Frame("video-2"))]
    width.value = 96
    ctx.gpu_limited_access.refusing = "depth32_float"
    each_frame(ctx)
    assert ctx.not_ready and "96x32" in ctx.not_ready[-1]
    cards.value = [CardElement("/World/Guest")]
    each_frame(ctx)

    shown = color_kernel.draws[-1]["bindings"]["card_video_0"]
    assert shown is not shown_first and shown.copied_from == "video-2", (
        "the frame that drew nothing copied nothing in, so the one after it does"
    )


def test_an_element_naming_no_camera_card_is_warned_of_once_and_draws_nothing(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    warnings: "list[str]" = []
    monkeypatch.setattr(tatolab.scene.scene_render.log, "warning", warnings.append)
    cards = ValueInput([CardElement("/World/Floor", video=Frame("floor-video"))])
    each_frame, ctx, states, _, _ = a_scene_render(cards=cards)
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    each_frame(ctx)
    each_frame(ctx)

    draw = ctx.gpu_full_access.kernels[0].draws[-1]
    assert card_slots_drawn(draw) == (0, 0)
    assert warnings == [
        "Scene Render's `cards` names '/World/Floor', which is no camera card or camera background of its scene"
    ]


def test_an_element_past_the_image_slots_is_warned_of_and_not_drawn(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    warnings: "list[str]" = []
    monkeypatch.setattr(tatolab.scene.scene_render.log, "warning", warnings.append)
    elements = [CardElement("/World/Guest") for _ in range(CARD_IMAGE_SLOTS)]
    elements.append(CardElement("/World/Presenter", video=Frame("late-video")))
    each_frame, ctx, states, _, _ = a_scene_render(cards=ValueInput(elements))
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    each_frame(ctx)

    draw = ctx.gpu_full_access.kernels[0].draws[0]
    assert card_slots_drawn(draw) == (0, 0)
    assert warnings == [f"Scene Render draws the first {CARD_IMAGE_SLOTS} elements of `cards`, not '/World/Presenter'"]


def test_the_color_pass_blends_a_shadow_over_what_it_falls_on_and_the_others_do_not_blend():
    _, ctx, _, _, _ = a_scene_render()
    color_kernel, depth_kernel, pick_kernel = ctx.gpu_full_access.kernels[:3]

    assert color_kernel.arguments["color_blend"] == {
        "src_color_factor": "one",
        "dst_color_factor": "one_minus_src_alpha",
        "src_alpha_factor": "one",
        "dst_alpha_factor": "one_minus_src_alpha",
    }
    assert "color_blend" not in depth_kernel.arguments and "color_blend" not in pick_kernel.arguments


def test_the_scene_render_declares_cards_as_a_pin_group_of_video_mask_and_depth_and_the_prim():
    cards, _material_pictures, _more_cameras = SceneRender.pin_groups

    assert cards.name == "cards"
    declared: "dict[str, Any]" = {member.port: member for member in cards.members}
    assert list(declared) == ["video", "mask", "depth", "prim"]
    formats = {
        port: declared[port].pin_declaration["pin_type"]["pin_type"]["pixel_formats"]
        for port in ("video", "mask", "depth")
    }
    assert formats == {"video": ["rgba8_unorm"], "mask": ["r8_unorm"], "depth": ["r32_float"]}
    assert declared["prim"].form == "field" and declared["prim"].default == ""


def test_a_slot_with_no_frames_binds_an_empty_video_a_mask_that_shows_all_and_a_depth_all_far(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    each_frame(ctx)

    bound = ctx.gpu_full_access.kernels[0].draws[0]["bindings"]
    video, mask, depth = (bound[name] for name in card_binding_names(0))
    assert (video.writes, mask.writes, depth.writes) == (1, 1, 1)
    assert not video.pixels.any() and (mask.pixels == 255).all() and not depth.pixels.any()


def test_a_slot_whose_element_names_another_card_shows_none_of_the_frames_landed_before(tmp_path: Path):
    element = CardElement("/World/Guest", video=Frame("guest-video"))
    cards = ValueInput([element])
    each_frame, ctx, states, _, _ = a_scene_render(cards=cards)
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    each_frame(ctx)

    cards.value = [element.with_prim("/World/Presenter")]
    each_frame(ctx)

    draw = ctx.gpu_full_access.kernels[0].draws[-1]
    assert card_slots_drawn(draw) == (0, 0), "the Presenter waits for a video of its own"
    assert draw["bindings"]["card_video_0"].width == 1


def test_an_element_naming_no_card_yet_draws_nothing_and_is_not_warned_of(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    warnings: "list[str]" = []
    monkeypatch.setattr(tatolab.scene.scene_render.log, "warning", warnings.append)
    each_frame, ctx, states, _, _ = a_scene_render(cards=ValueInput([CardElement("", video=Frame("video"))]))
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    each_frame(ctx)

    draw = ctx.gpu_full_access.kernels[0].draws[0]
    assert card_slots_drawn(draw) == (0, 0)
    assert "video" not in dict(ctx.gpu_limited_access.copies), "its frames are not copied in"
    assert warnings == []


A_FACE_FILTER_ROOM_USDA = """#usda 1.0
def Xform "World"
{
    def Camera "Shot"
    {
    }

    def CameraBackground "Video"
    {
    }

    def FaceAnchor "Face"
    {
        def Mesh "Glasses"
        {
            int[] faceVertexCounts = [3]
            int[] faceVertexIndices = [0, 1, 2]
            point3f[] points = [(-7, 0, 0), (7, 0, 0), (0, 2, 0)]
        }

        def HeadOccluder "Head"
        {
        }
    }
}
"""


def test_an_element_naming_a_camera_background_maps_it_to_the_slot_it_draws_its_video_from(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    warnings: "list[str]" = []
    monkeypatch.setattr(tatolab.scene.scene_render.log, "warning", warnings.append)
    room = tmp_path / "face.usda"
    room.write_text(A_FACE_FILTER_ROOM_USDA)
    cards = ValueInput([CardElement("/World/Video", video=Frame("camera-video", 1280, 720))])
    each_frame, ctx, states, _, _ = a_scene_render(cards=cards)
    states.waiting.append(SceneState(str(room)))
    each_frame(ctx)

    draw = ctx.gpu_full_access.kernels[0].draws[0]
    assert card_slots_drawn(draw) == (1, 0), "the background, number 1 with no cards, draws from slot 0"
    assert draw["bindings"]["card_video_0"] is dict(ctx.gpu_limited_access.copies)["camera-video"]
    assert draw["index_count"] == 6 + 16 * 24 * 6 + 24 * 24 * 6 + 3, (
        "the background's quad, the occluder, the grid of its live face and the glasses"
    )
    assert warnings == []


def test_a_landing_put_back_has_the_next_frame_land_in_the_texture_it_named():
    gpu = GpuStandIn()
    card_images = CardImages()
    landed_in: "list[Any]" = []
    for number in range(CARD_VIDEO_FRAMES_HELD + 3):
        card_images.land(gpu, [CardElement("/World/Guest", video=Frame(f"video-{number}"))])
        ((_, landing),) = card_images.copies
        landed_in.append(landing)
        if number == 2:
            card_images.undo_this_landing()
        else:
            card_images.landed(card_images.imported.get)
    assert landed_in[3] is landed_in[2], "the frame after the one put back lands where it would have"
    kept = [each for number, each in enumerate(landed_in) if number != 2]
    assert len({id(each) for each in kept[:CARD_VIDEO_FRAMES_HELD]}) == CARD_VIDEO_FRAMES_HELD
    assert kept[CARD_VIDEO_FRAMES_HELD] is kept[0], "the ninth frame kept lands over the oldest"


def test_a_slot_lands_its_frames_in_textures_the_node_holds_for_its_frame_program_to_copy_into():
    gpu = GpuStandIn()
    card_images = CardImages()
    card_images.land(gpu, [CardElement("/World/Guest", video=Frame("video", 64, 32), mask=Frame("mask", 64, 32))])
    landing = card_images.landing()

    video_landings = [each for each in gpu.acquired if each.format == "rgba8_unorm" and each.width == 64]
    assert len(video_landings) == CARD_VIDEO_FRAMES_HELD
    assert all(each.copied_into_by_a_frame_program for each in video_landings)
    assert len(landing.copies) == CARD_VIDEO_FRAMES_HELD + 1, "a copy into each of the video's and the mask's"
    assert [flag for flag, enabled in landing.enabled.items() if enabled] == [
        "card 0 video lands in 0",
        "card 0 mask lands in 0",
    ]
    assert sorted(landing.imported.values()) == ["mask", "video"]


def test_a_card_video_playing_runs_from_the_program_declared_once(tmp_path: Path):
    cards = ValueInput([CardElement("/World/Guest", video=Frame("video-0"), mask=Frame("mask-0"))])
    each_frame, ctx, states, _, _ = a_scene_render(cards=cards)
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    each_frame(ctx)
    (program,) = ctx.gpu_limited_access.frame_programs.values()
    declared = len(program.declarations)

    color_kernel = ctx.gpu_full_access.kernels[0]
    for number in range(1, 2 * CARD_VIDEO_FRAMES_HELD):
        cards.value = [
            CardElement(
                "/World/Guest",
                video=Frame(f"video-{number}", timestamp_ns=number),
                mask=Frame(f"mask-{number}", timestamp_ns=number),
            )
        ]
        each_frame(ctx)
        shown = color_kernel.draws[-1]["bindings"]["card_video_0"]
        assert shown.copied_from == f"video-{number}", "each frame shows the video frame its mask was found in"
    assert len(program.declarations) == declared, "a video playing declares nothing"


def test_a_card_video_of_a_new_size_lands_in_new_textures_and_lets_go_of_the_old(tmp_path: Path):
    cards = ValueInput([CardElement("/World/Guest", video=Frame("small", 8, 4))])
    each_frame, ctx, states, _, _ = a_scene_render(cards=cards)
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    each_frame(ctx)
    small = [each for each in ctx.gpu_limited_access.acquired if each.copied_into_by_a_frame_program]

    cards.value = [CardElement("/World/Guest", video=Frame("large", 16, 8))]
    each_frame(ctx)

    assert all(each.closed for each in small)
    shown = ctx.gpu_full_access.kernels[0].draws[-1]["bindings"]["card_video_0"]
    assert (shown.width, shown.height, shown.copied_from) == (16, 8, "large")


def test_the_editor_view_binds_the_landing_texture_the_frame_shows(tmp_path: Path):
    editor = EditorViewInputs()
    cards = ValueInput([CardElement("/World/Guest", video=Frame("guest-video"))])
    each_frame, ctx, states, _, _ = a_scene_render(cards=cards, editor=editor)
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    editor.camera.value = a_camera_at((0.0, 2.0, 4.0), (0.0, 0.0, 0.0))
    each_frame(ctx)

    frame_draw, _frame_cards, editor_draw, _editor_cards = ctx.gpu_full_access.kernels[0].draws
    shown = frame_draw["bindings"]["card_video_0"]
    assert shown.copied_from == "guest-video"
    assert editor_draw["bindings"]["card_video_0"] is shown, "the editor view shows the frame the stage camera does"


def test_a_mask_of_a_new_size_the_gpu_refuses_leaves_the_slot_showing_the_mask_before_it(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    monkeypatch.setattr(tatolab.scene.scene_render.log, "warning", lambda message, **attrs: None)
    cards = ValueInput([CardElement("/World/Guest", video=Frame("video-1"), mask=Frame("mask-1", 8, 4))])
    each_frame, ctx, states, _, _ = a_scene_render(cards=cards)
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    each_frame(ctx)
    color_kernel = ctx.gpu_full_access.kernels[0]
    shown_first = color_kernel.draws[-1]["bindings"]["card_mask_0"]
    assert shown_first.copied_from == "mask-1"

    cards.value = [CardElement("/World/Guest", mask=Frame("mask-2", 16, 8))]
    ctx.gpu_limited_access.refusing = "r8_unorm"
    each_frame(ctx)

    shown = color_kernel.draws[-1]["bindings"]["card_mask_0"]
    assert shown is shown_first and not shown.closed, "the slot keeps the mask before the one refused"
