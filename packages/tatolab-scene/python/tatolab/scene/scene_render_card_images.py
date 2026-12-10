# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The live images a Scene Render's camera cards show: each image slot's video, mask and depth
frames copied into textures the node owns, in the frame's own submission ahead of its passes,
and which camera card draws from which slot.

A mask comes from a model that reads the same video frame, so it arrives after that frame. A
slot keeps its newest video frames and shows the one its newest mask was found in, so the mask
cuts the person out where the frame shows them."""

from __future__ import annotations

from collections import deque
from dataclasses import dataclass
from typing import Annotated, Any, Callable

from tatolab.stream import (
    Description,
    InputPin,
    Label,
    NodeOutputTextureRing,
    StreamDelivery,
    Texture,
    TexturePixelFormats,
)

from .scene_render_card_slots import CARD_IMAGE_SLOTS, card_binding_names, pack_card_slots

#: A camera card's images, as the nodes that make them write them: its video, its mask and
#: its depth picture.
CARD_VIDEO_FORMAT = "rgba8_unorm"
CARD_MASK_FORMAT = "r8_unorm"
CARD_DEPTH_FORMAT = "r32_float"
CARD_IMAGE_FORMATS = (CARD_VIDEO_FORMAT, CARD_MASK_FORMAT, CARD_DEPTH_FORMAT)
CARD_IMAGE_KINDS = ("video", "mask", "depth")
CARD_IMAGE_USAGE = ["texture_binding"]

#: How many of a slot's newest video frames are kept for its mask to catch up with: a person
#: mask arrives a frame or a few after its video frame, and a slower model only further behind.
CARD_VIDEO_FRAMES_HELD = 8


@dataclass(frozen=True)
class CameraCardImages:
    """One element of a Scene Render's `cards`: the live images a camera card or camera
    background prim shows."""

    video: InputPin[
        Annotated[
            Texture,
            TexturePixelFormats(CARD_VIDEO_FORMAT),
            StreamDelivery("newest"),
            Description("The video the card shows, as wide as its shape for the card's height"),
            Label("Video"),
        ]
    ]
    mask: InputPin[
        Annotated[
            Texture,
            TexturePixelFormats(CARD_MASK_FORMAT),
            StreamDelivery("newest"),
            Description(
                "What of the video shows: white where it shows and black where it is cut away, "
                "as Segment body parts writes a person; all of it shows without one. The card "
                "shows the video frame its newest mask was found in"
            ),
            Label("Mask"),
        ]
    ]
    depth: InputPin[
        Annotated[
            Texture,
            TexturePixelFormats(CARD_DEPTH_FORMAT),
            StreamDelivery("newest"),
            Description(
                "How near each pixel of the video is, 1 nearest, as Estimate depth writes it; "
                "the card pushes its near parts toward its front by its `relief`"
            ),
            Label("Depth"),
        ]
    ]
    prim: Annotated[
        str,
        Description(
            "The camera card or camera background prim the images stand on, by its path, such as "
            "`/Set/Card`."
        ),
    ] = ""


@dataclass(frozen=True)
class HeldVideoFrame:
    """A video frame copied into one of a slot's textures."""

    timestamp_ns: int
    width: int
    height: int
    texture: Any


def video_frame_its_mask_was_found_in(
    held: "deque[HeldVideoFrame | None]", mask_timestamp_ns: "int | None"
) -> Any:
    """The texture a slot shows out of the frames in `held`, or None where it holds none: the
    frame its newest mask was found in, or where Scene Render did not read that frame, the one
    nearest it in time, the earlier of two as near. Without a mask, the newest frame."""
    frames = [frame for frame in held if frame is not None]
    if not frames:
        return None
    if mask_timestamp_ns is None:
        return frames[-1].texture
    return min(frames, key=lambda frame: abs(frame.timestamp_ns - mask_timestamp_ns)).texture


class CardImages:
    """The textures each image slot's frames are copied into, which the passes read, and the
    stand-ins bound where a slot has none: an empty video, a mask that shows everything and a
    depth picture that is all far."""

    def __init__(self) -> None:
        self.copies: "list[tuple[str, Any]]" = []
        """This frame's copies, each `(frame surface id, landing texture)`, which its submission
        runs ahead of its passes."""
        # The slots as they stood before this frame's landing, put back if the frame fails before
        # its submission has run, and the slots whose video ring this landing took a texture from.
        self._before_this_landing: "tuple[Any, ...] | None" = None
        self._video_textures_taken_by_slot: "list[int]" = []
        # This landing's source frames, held until the submission copying them has run, so no
        # producer takes a frame's slot back before its copy reads it.
        self._source_frames_held: "list[Any]" = []
        self._rings = [
            [
                NodeOutputTextureRing(
                    image_format, CARD_IMAGE_USAGE, depth=CARD_VIDEO_FRAMES_HELD if kind == "video" else 1
                )
                for image_format, kind in zip(CARD_IMAGE_FORMATS, CARD_IMAGE_KINDS)
            ]
            for _ in range(CARD_IMAGE_SLOTS)
        ]
        self._newest: "list[list[Any]]" = [[None] * 3 for _ in range(CARD_IMAGE_SLOTS)]
        # Each slot's video frames, one for each texture its video ring last handed out, oldest
        # first, or None for one whose copy never ran. The ring never hands out a texture newer
        # than the oldest one here, so each stays as it was copied while it is held.
        self._held_videos: "list[deque[HeldVideoFrame | None]]" = [
            deque(maxlen=CARD_VIDEO_FRAMES_HELD) for _ in range(CARD_IMAGE_SLOTS)
        ]
        self._newest_mask_timestamps_ns: "list[int | None]" = [None] * CARD_IMAGE_SLOTS
        # The card prim each slot's frames were landed for, so a slot whose element names
        # another card shows none of the frames landed for the one before.
        self._landed_for: "list[str | None]" = [None] * CARD_IMAGE_SLOTS
        self._stand_ins: "list[Any] | None" = None

    def _stand_ins_for(self, gpu: Any) -> "list[Any]":
        if self._stand_ins is None:
            stand_ins = [gpu.acquire_texture(1, 1, image_format, CARD_IMAGE_USAGE) for image_format in CARD_IMAGE_FORMATS]
            for stand_in, fill in zip(stand_ins, (0, 255, 0.0)):
                stand_in.lock(read_only=False)
                try:
                    stand_in.as_numpy()[...] = fill
                finally:
                    stand_in.unlock()
            self._stand_ins = stand_ins
        return self._stand_ins

    def _forget(self, slot: int) -> None:
        self._newest[slot] = [None] * 3
        self._held_videos[slot].clear()
        self._newest_mask_timestamps_ns[slot] = None

    def land(self, gpu: Any, elements: "list[Any]") -> "list[str]":
        """Take each slot's newest frames into a texture of its ring, as `copies` this frame's
        submission runs ahead of its passes, and forget the frames of a slot no element holds or
        whose element names another card. Returns why each frame the GPU refused a texture for
        was skipped; the slot keeps the frame before it. A submission that fails puts the slots
        back with `undo_this_landing`."""
        refused: "list[str]" = []
        self.copies = []
        self._source_frames_held = []
        self._video_textures_taken_by_slot = []
        self._before_this_landing = (
            [list(newest) for newest in self._newest],
            [deque(held, maxlen=CARD_VIDEO_FRAMES_HELD) for held in self._held_videos],
            list(self._newest_mask_timestamps_ns),
            list(self._landed_for),
        )
        for slot in range(CARD_IMAGE_SLOTS):
            element = elements[slot] if slot < len(elements) else None
            prim = element.prim if element is not None else None
            if prim != self._landed_for[slot]:
                self._forget(slot)
                self._landed_for[slot] = prim
            if element is None or not prim:
                # No element, or one just added whose card is not named yet: it waits quietly.
                continue
            held = self._held_videos[slot]
            for index, pin in enumerate((element.video, element.mask, element.depth)):
                frame = pin.read()
                if frame is None:
                    continue
                if index == 0 and any(
                    (each.width, each.height) != (frame.width, frame.height) for each in held if each is not None
                ):
                    # The ring replaces its textures with ones the new size.
                    held.clear()
                    self._newest[slot][0] = None
                try:
                    landing = self._rings[slot][index].next_texture_for_this_frame(gpu, frame.width, frame.height)
                except RuntimeError as refusal:
                    refused.append(f"Scene Render skips a frame of {element.prim!r}'s {CARD_IMAGE_KINDS[index]}: {refusal}")
                    continue
                self.copies.append((frame.surface_id, landing))
                self._source_frames_held.append(frame)
                if index == 0:
                    self._video_textures_taken_by_slot.append(slot)
                self._newest[slot][index] = landing
                if index == 0:
                    held.append(HeldVideoFrame(frame.timestamp_ns, frame.width, frame.height, landing))
                elif index == 1:
                    self._newest_mask_timestamps_ns[slot] = frame.timestamp_ns
            shown = video_frame_its_mask_was_found_in(held, self._newest_mask_timestamps_ns[slot])
            if shown is not None:
                self._newest[slot][0] = shown
        return refused

    def landed(self) -> None:
        """Keep this frame's landing: the submission holding its copies has run."""
        self._before_this_landing = None
        self.copies = []
        self._source_frames_held = []

    def undo_this_landing(self) -> None:
        """Put the slots back as they stood before this frame's landing, when the frame failed
        before the submission holding its copies ran: no slot keeps a frame whose texture missed
        its copy. Each video texture the landing took from a ring is held as None, so the held
        frames stay one for each texture the ring handed out."""
        if self._before_this_landing is None:
            return
        newest, held_videos, mask_timestamps_ns, landed_for = self._before_this_landing
        for slot in self._video_textures_taken_by_slot:
            held_videos[slot].append(None)
        self._newest, self._held_videos = newest, held_videos
        self._newest_mask_timestamps_ns, self._landed_for = mask_timestamps_ns, landed_for
        self._before_this_landing = None
        self.copies = []
        self._source_frames_held = []

    def has_video(self, slot: int) -> bool:
        return self._newest[slot][0] is not None

    def bindings(self, gpu: Any) -> "dict[str, Any]":
        """Each slot's images as the passes bind them, a stand-in where a slot has none."""
        stand_ins = self._stand_ins_for(gpu)
        bound: "dict[str, Any]" = {}
        for slot in range(CARD_IMAGE_SLOTS):
            for index, name in enumerate(card_binding_names(slot)):
                bound[name] = self._newest[slot][index] or stand_ins[index]
        return bound


def card_slots_of(card_paths: "list[str]", elements: "list[Any]", has_video: "Callable[[int], bool]") -> "tuple[int, int]":
    """The push constants' `card_slots`: each camera card an element of `cards` names, among
    the first `CARD_IMAGE_SLOTS` and holding a video, drawn from that element's slot."""
    number_of = {path: number for number, path in enumerate(card_paths, start=1)}
    slot_of_card: "dict[int, int]" = {}
    for slot, element in enumerate(elements[:CARD_IMAGE_SLOTS]):
        number = number_of.get(element.prim)
        if number is not None and has_video(slot):
            slot_of_card[number] = slot
    return pack_card_slots(slot_of_card)
