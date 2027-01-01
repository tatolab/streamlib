# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The live images a Scene Render's camera cards show: each image slot's video, mask and depth
frames copied into textures the node owns, in the frame's own submission ahead of its passes,
and which camera card draws from which slot.

A mask comes from a model that reads the same video frame, so it arrives after that frame. A
slot keeps its newest video frames and shows the one its newest mask was found in, so the mask
cuts the person out where the frame shows them. Copies placed from what a model found in a frame
are drawn with that frame the same way, once it is their turn."""

from __future__ import annotations

from dataclasses import dataclass, field
from typing import AbstractSet, Annotated, Any, Callable, Iterable, Sequence

from tatolab.sdk import (
    Description,
    InputPin,
    Label,
    StreamDelivery,
    Texture,
    TexturePixelFormats,
)

from .copies_with_their_frames import CopiesWithTheirFrames
from .scene_render_card_slots import CARD_IMAGE_SLOTS, MOST_CARDS_MAPPED, card_binding_names, pack_card_slots
from .scene_render_frame_passes import CARD_LANDING_COPY
from .scene_render_frame_program import Choice, FrameCopy, ProgramImport
from .scene_state import ObjectCopies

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
    """A video frame copied into one of a slot's landing textures."""

    timestamp_ns: int
    width: int
    height: int
    texture: Any


def video_frame_its_mask_was_found_in(
    held: "Iterable[HeldVideoFrame | None]",
    mask_timestamp_ns: "int | None",
    copies_found_in: "AbstractSet[int]" = frozenset(),
) -> Any:
    """The texture a slot shows out of the frames in `held`, oldest first, or None where it holds none: the
    frame its newest mask was found in, or where Scene Render did not read that frame, the one
    nearest it in time, the earlier of two as near. Without a mask, the newest of those the copies
    drawn were found in, by their stamps `copies_found_in`, or the newest frame."""
    frames = [frame for frame in held if frame is not None]
    if not frames:
        return None
    if mask_timestamp_ns is None:
        with_copies = [frame for frame in frames if frame.timestamp_ns in copies_found_in]
        return (with_copies or frames)[-1].texture
    return min(frames, key=lambda frame: abs(frame.timestamp_ns - mask_timestamp_ns)).texture


def landing_flag(slot: int, kind: int, index: int) -> str:
    """The enable flag of the copy landing a frame of slot `slot`'s image `kind` in its
    `index`th landing texture."""
    return f"card {slot} {CARD_IMAGE_KINDS[kind]} lands in {index}"


@dataclass(frozen=True)
class CardLanding:
    """One frame's landing of the cards' frames: the copies ahead of its passes, each copy's
    enable flag's state, and the frame each import reads, by its surface id."""

    copies: "list[FrameCopy]"
    enabled: "dict[str, bool]"
    imported: "dict[ProgramImport, str]"

    def beside(self, other: "CardLanding") -> "CardLanding":
        """This landing and `other`'s copies after it, in one."""
        return CardLanding(
            self.copies + other.copies, {**self.enabled, **other.enabled}, {**self.imported, **other.imported}
        )


@dataclass
class _Landings:
    """The textures one image of a slot lands its frames in, all of one size, the next one a
    frame lands in, and for a video, the frame each holds, by its place, or None for one no copy
    has filled."""

    textures: "list[Any]"
    size: "tuple[int, int]"
    next_index: int = 0
    held: "list[HeldVideoFrame | None]" = field(default_factory=list)

    def kept(self) -> "_Landings":
        return _Landings(self.textures, self.size, self.next_index, list(self.held))

    def held_oldest_first(self) -> "list[HeldVideoFrame | None]":
        """The frames held, in the order they landed: from the next texture a frame lands in."""
        return self.held[self.next_index :] + self.held[: self.next_index]


@dataclass
class _FramesNamed:
    """The frames one image of a slot named for its import, by which the frame it read is known.

    A frame a node on another rate wrote is read once the GPU has finished it, and the import's
    frame before it until then, which only the frame that ran says."""

    timestamps_ns: "dict[str, int]" = field(default_factory=dict)
    """When each frame named since the one read last, itself among them, was captured, by its
    surface id, oldest first."""
    read_last: "str | None" = None
    """The surface id of the frame that landed last."""
    awaited: "Any | None" = None
    """The newest frame named, held while it has not been read, to be named again."""

    def kept(self) -> "_FramesNamed":
        """The state a failed frame puts back. When each frame was captured stays known: the
        import may still read one the failed frame named."""
        return _FramesNamed(self.timestamps_ns, self.read_last, self.awaited)

    def was_read(self, surface_id: str) -> None:
        """Note the frame read, and forget each frame named before it."""
        for earlier in list(self.timestamps_ns):
            if earlier == surface_id:
                break
            del self.timestamps_ns[earlier]
        self.read_last = surface_id


@dataclass(frozen=True)
class _LandingNamed:
    """One frame this frame names for slot `slot`'s image `kind`, and the place among its landing
    textures it lands in."""

    slot: int
    kind: int
    index: int
    frame: Any


class CardImages:
    """The textures each image slot's frames land in, which the passes read, and the stand-ins
    bound where a slot has none: an empty video, a mask that shows everything and a depth picture
    that is all far.

    The frame program imports each slot's newest frames and copies each into the landing texture
    the frame names: one of `CARD_VIDEO_FRAMES_HELD` a video rotates through, and one each for its
    mask and depth. The landing textures are the node's own, of the size of the frames, so the
    program's structure holds while a video plays; a pass reads the one a slot shows through a
    selector among them and the stand-in."""

    def __init__(self) -> None:
        self.imports = [
            [
                ProgramImport(f"card {slot} {kind}", image_format, ("texture_binding",))
                for image_format, kind in zip(CARD_IMAGE_FORMATS, CARD_IMAGE_KINDS)
            ]
            for slot in range(CARD_IMAGE_SLOTS)
        ]
        """Each slot's import of its video, mask and depth frames."""
        self.imported: "dict[ProgramImport, str]" = {}
        """This frame's frames, by the import each lands through."""
        self.copies: "list[tuple[str, Any]]" = []
        """This frame's copies, each `(frame surface id, landing texture)`."""
        self._landings: "list[list[_Landings | None]]" = [[None] * 3 for _ in range(CARD_IMAGE_SLOTS)]
        self._shown: "list[list[Any]]" = [[None] * 3 for _ in range(CARD_IMAGE_SLOTS)]
        self._newest_mask_timestamps_ns: "list[int | None]" = [None] * CARD_IMAGE_SLOTS
        self.copies_drawn: "tuple[ObjectCopies, ...]" = ()
        """The scene's instanced copies as this frame draws them."""
        self._copies_with_their_frames = CopiesWithTheirFrames()
        self._frames_named = [[_FramesNamed() for _ in range(3)] for _ in range(CARD_IMAGE_SLOTS)]
        self._named_this_frame: "list[_LandingNamed]" = []
        # The card prim each slot's frames were landed for, so a slot whose element names
        # another card shows none of the frames landed for the one before.
        self._landed_for: "list[str | None]" = [None] * CARD_IMAGE_SLOTS
        # The slots as they stood before this frame's landing, put back if the frame fails before
        # the engine takes its submission.
        self._before_this_landing: "tuple[Any, ...] | None" = None
        self._stand_ins: "list[Any] | None" = None

    def _stand_ins_for(self, gpu: Any) -> "list[Any]":
        if self._stand_ins is None:
            stand_ins = [
                gpu.acquire_texture(1, 1, image_format, CARD_IMAGE_USAGE, stays_in_the_node=True)
                for image_format in CARD_IMAGE_FORMATS
            ]
            for stand_in, fill in zip(stand_ins, (0, 255, 0.0)):
                stand_in.lock(read_only=False)
                try:
                    stand_in.as_numpy()[...] = fill
                finally:
                    stand_in.unlock()
            self._stand_ins = stand_ins
        return self._stand_ins

    def _state(self) -> "tuple[Any, ...]":
        return (
            [[landings.kept() if landings is not None else None for landings in slot] for slot in self._landings],
            [list(shown) for shown in self._shown],
            list(self._newest_mask_timestamps_ns),
            list(self._landed_for),
            [[named.kept() for named in slot] for slot in self._frames_named],
        )

    def _let_go_of(self, slot: int, kind: int) -> None:
        """Close the landing textures of slot `slot`'s image `kind`, in this frame and in the
        state a failed frame puts back."""
        landings = self._landings[slot][kind]
        if landings is None:
            return
        for texture in landings.textures:
            texture.close()
        self._landings[slot][kind] = None
        self._shown[slot][kind] = None
        if self._before_this_landing is not None:
            self._before_this_landing[0][slot][kind] = None
            self._before_this_landing[1][slot][kind] = None

    def _forget(self, slot: int) -> None:
        for kind in range(3):
            self._let_go_of(slot, kind)
            # What it named is still what its import may read next.
            self._frames_named[slot][kind].read_last = None
            self._frames_named[slot][kind].awaited = None
        self._newest_mask_timestamps_ns[slot] = None

    def _landings_for(self, gpu: Any, slot: int, kind: int, size: "tuple[int, int]") -> _Landings:
        """Slot `slot`'s landing textures for its image `kind`, of `size`: those it holds, or new
        ones in place of those of another size, the old let go of once every new one is held.
        Raises `RuntimeError` where the GPU refuses one, keeping those it held."""
        landings = self._landings[slot][kind]
        if landings is not None and landings.size == size:
            return landings
        count = CARD_VIDEO_FRAMES_HELD if kind == 0 else 1
        textures: "list[Any]" = []
        try:
            for _ in range(count):
                textures.append(
                    gpu.acquire_texture(
                        *size,
                        CARD_IMAGE_FORMATS[kind],
                        CARD_IMAGE_USAGE,
                        copied_into_by_a_frame_program=True,
                        stays_in_the_node=True,
                    )
                )
        except RuntimeError:
            for texture in textures:
                texture.close()
            raise
        self._let_go_of(slot, kind)
        landings = _Landings(textures, size, held=[None] * count if kind == 0 else [])
        self._landings[slot][kind] = landings
        return landings

    def _stamps_landed(self) -> "set[int]":
        """The stamps of the video frames landed before this frame. Which frame an import reads is
        known only once the frame ran, so those this frame names are not among them. Nor are
        those of a card with a mask, which shows the frame its mask was found in: copies that
        waited for another would leave it."""
        named = {(landing.slot, landing.index) for landing in self._named_this_frame if landing.kind == 0}
        return {
            frame.timestamp_ns
            for slot, (video, _, _) in enumerate(self._landings)
            if video is not None and self._newest_mask_timestamps_ns[slot] is None
            for index, frame in enumerate(video.held)
            if frame is not None and (slot, index) not in named
        }

    def land(
        self, gpu: Any, elements: "list[Any]", copies: "Sequence[ObjectCopies]" = (), now_ns: int = 0
    ) -> "list[str]":
        """Name each slot's newest frames as this frame's imports, each landing in the next of its
        landing textures, and forget the frames of a slot no element holds or whose element names
        another card. A frame named before and not read yet is named again where no newer one
        arrived. Returns why each frame the GPU refused a texture for was skipped; the slot
        keeps the frame before it. A frame that fails before the engine takes its
        submission puts the slots back with `undo_this_landing`, all but one now for another card,
        whose frames before are gone.

        Of the scene's newest `copies`, those found in a frame a card holds are drawn, as
        `copies_drawn`, when it is their turn at `now_ns`, with that card showing the frame."""
        refused: "list[str]" = []
        self.imported = {}
        self.copies = []
        # Holds each source frame until the engine takes the submission copying it and holds it
        # itself, so no producer takes a frame's slot back before its copy reads it.
        self._named_this_frame = []
        for slot in range(CARD_IMAGE_SLOTS):
            prim = elements[slot].prim if slot < len(elements) else None
            if prim != self._landed_for[slot]:
                self._forget(slot)
                self._landed_for[slot] = prim
        self._before_this_landing = self._state()
        for slot in range(CARD_IMAGE_SLOTS):
            element = elements[slot] if slot < len(elements) else None
            if element is None or not element.prim:
                # No element, or one just added whose card is not named yet: it waits quietly.
                continue
            for kind, pin in enumerate((element.video, element.mask, element.depth)):
                named = self._frames_named[slot][kind]
                frame = pin.read()
                if frame is None:
                    frame = named.awaited
                if frame is None:
                    continue
                try:
                    landings = self._landings_for(gpu, slot, kind, (frame.width, frame.height))
                except RuntimeError as refusal:
                    refused.append(f"Scene Render skips a frame of {element.prim!r}'s {CARD_IMAGE_KINDS[kind]}: {refusal}")
                    named.awaited = None
                    continue
                self._named_this_frame.append(_LandingNamed(slot, kind, landings.next_index, frame))
                named.timestamps_ns[frame.surface_id] = frame.timestamp_ns
                landing = landings.textures[landings.next_index]
                if kind == 0:
                    landings.held[landings.next_index] = HeldVideoFrame(
                        frame.timestamp_ns, frame.width, frame.height, landing
                    )
                else:
                    self._shown[slot][kind] = landing
                    if kind == 1:
                        self._newest_mask_timestamps_ns[slot] = frame.timestamp_ns
                landings.next_index = (landings.next_index + 1) % len(landings.textures)
                self.imported[self.imports[slot][kind]] = frame.surface_id
                self.copies.append((frame.surface_id, landing))
        self.copies_drawn = self._copies_with_their_frames.take_up(now_ns, copies, self._stamps_landed())
        copies_found_in = self._copies_with_their_frames.frames_found_in()
        for slot, (video, _, _) in enumerate(self._landings):
            if video is not None:
                self._shown[slot][0] = video_frame_its_mask_was_found_in(
                    video.held_oldest_first(), self._newest_mask_timestamps_ns[slot], copies_found_in
                )
        return refused

    def landing(self) -> CardLanding:
        """This frame's landing as its frame program runs it: the copy into each landing
        texture, from its slot's import, each under its own enable flag, on for each copy of a
        frame this frame names, and the frame each import reads."""
        copies: "list[FrameCopy]" = []
        enabled: "dict[str, bool]" = {}
        landed = {id(landing) for _, landing in self.copies}
        for slot in range(CARD_IMAGE_SLOTS):
            for kind, landings in enumerate(self._landings[slot]):
                if landings is None:
                    continue
                for index, landing in enumerate(landings.textures):
                    flag = landing_flag(slot, kind, index)
                    copies.append(FrameCopy(self.imports[slot][kind], landing, CARD_LANDING_COPY, flag))
                    enabled[flag] = id(landing) in landed
        return CardLanding(copies, enabled, dict(self.imported))

    def landed(self, surface_id_read_by: "Callable[[ProgramImport], str | None]") -> None:
        """Keep this frame's landing, the engine having taken the submission holding its copies,
        each stamped with the time of the frame its import read, as `surface_id_read_by` answers
        it. An import that read an earlier frame than the one named has that one named again by
        the next landing."""
        for landing in self._named_this_frame:
            named = self._frames_named[landing.slot][landing.kind]
            imported = self.imports[landing.slot][landing.kind]
            read = surface_id_read_by(imported)
            if read is None:
                raise RuntimeError(f"Scene Render named a frame for {imported.name!r}, which read none")
            named.awaited = None
            if read != landing.frame.surface_id:
                named.awaited = landing.frame
                self._stamp_with_the_frame_read(landing, named.timestamps_ns[read], read == named.read_last)
            named.was_read(read)
        self._before_this_landing = None
        self.imported = {}
        self.copies = []
        self._named_this_frame = []

    def _stamp_with_the_frame_read(self, landing: _LandingNamed, timestamp_ns: int, landed_before: bool) -> None:
        """Stamp what `landing` landed `timestamp_ns`, the time of the frame read. One that
        `landed_before` is held already, so the next frame lands over this copy of it."""
        if landing.kind == 1:
            self._newest_mask_timestamps_ns[landing.slot] = timestamp_ns
        landings = self._landings[landing.slot][landing.kind]
        if landing.kind != 0 or landings is None:
            return
        frame = landing.frame
        landings.held[landing.index] = HeldVideoFrame(
            timestamp_ns, frame.width, frame.height, landings.textures[landing.index]
        )
        if landed_before:
            landings.next_index = landing.index

    def undo_this_landing(self, name_again: bool = True) -> None:
        """Put the slots back as they stood before this frame's landing, when the frame failed
        before the engine took the submission holding its copies: no slot shows a frame whose texture missed
        its copy, and each landing texture this frame named receives the next frame to land. With
        `name_again`, a frame this landing named is named again where no newer one arrives, since
        its pin hands it on only once; without it, none of them is, so a frame the engine refuses
        fails one tick and not each one after."""
        if self._before_this_landing is None:
            return
        landings, shown, mask_timestamps_ns, landed_for, frames_named = self._before_this_landing
        kept = {id(each.textures) for slot in landings for each in slot if each is not None}
        for slot in self._landings:
            for each in slot:
                if each is not None and id(each.textures) not in kept:
                    # Acquired by this landing, in place of none or of another size.
                    for texture in each.textures:
                        texture.close()
        self._landings, self._shown = landings, shown
        self._newest_mask_timestamps_ns, self._landed_for = mask_timestamps_ns, landed_for
        self._frames_named = frames_named
        for landing in self._named_this_frame:
            named = self._frames_named[landing.slot][landing.kind]
            if name_again:
                named.awaited = landing.frame
            elif named.awaited is landing.frame:
                named.awaited = None
        self._before_this_landing = None
        self.imported = {}
        self.copies = []
        self._named_this_frame = []

    def has_video(self, slot: int) -> bool:
        return self._shown[slot][0] is not None

    def bindings(self, gpu: Any) -> "dict[str, Any]":
        """Each slot's images as the passes bind them: a choice between the stand-in and the
        slot's landing textures, of the one it shows, or the stand-in where it has none."""
        stand_ins = self._stand_ins_for(gpu)
        bound: "dict[str, Any]" = {}
        for slot in range(CARD_IMAGE_SLOTS):
            for kind, name in enumerate(card_binding_names(slot)):
                landings, shown = self._landings[slot][kind], self._shown[slot][kind]
                if landings is None:
                    bound[name] = stand_ins[kind]
                    continue
                candidates = (stand_ins[kind], *landings.textures)
                chosen = 0 if shown is None else next(
                    index for index, candidate in enumerate(candidates) if candidate is shown
                )
                bound[name] = Choice(candidates, chosen)
        return bound


def cards_not_drawn(card_paths: "list[str]", elements: "list[Any]") -> "list[str]":
    """Why each element of `cards` that names a prim, `elements`, is drawn nowhere, where it is:
    `card_paths` are the camera cards and backgrounds of the scene."""
    warnings = []
    for index, element in enumerate(elements):
        if not element.prim:
            # Just added, its card not named yet.
            continue
        if index >= CARD_IMAGE_SLOTS:
            warnings.append(f"Scene Render draws the first {CARD_IMAGE_SLOTS} elements of `cards`, not {element.prim!r}")
        elif element.prim not in card_paths:
            warnings.append(
                f"Scene Render's `cards` names {element.prim!r}, which is no camera card or "
                "camera background of its scene"
            )
        elif card_paths.index(element.prim) >= MOST_CARDS_MAPPED:
            warnings.append(
                f"Scene Render draws the first {MOST_CARDS_MAPPED} camera cards and "
                f"backgrounds of its scene, not {element.prim!r}"
            )
    return warnings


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
