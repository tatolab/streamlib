# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The live pictures a Scene Render's materials read in place of their files' images: each
element's newest frame copied into a texture the node owns, in the frame's own submission ahead of
its passes, and bound after the drawing's own images."""

from __future__ import annotations

from dataclasses import dataclass, field
from typing import Annotated, Any, Callable, Iterable, Mapping

from tatolab.sdk import Description, InputPin, Label, StreamDelivery, Texture, TexturePixelFormats

from . import _native
from .scene_render_card_images import CARD_IMAGE_USAGE, CARD_VIDEO_FORMAT, CardLanding
from .scene_render_frame_passes import CARD_LANDING_COPY
from .scene_render_frame_program import FrameCopy, ProgramImport
from .scene_render_live_lights import GLOW_INPUT
from .scene_state import SceneState

#: How many material inputs one Scene Render draws from live pictures.
MOST_MATERIAL_PICTURES = 8

#: A material's input: the material prim's path and the input's name.
MaterialInputName = tuple[str, str]
#: What an element's frames land for: its material input, and the links its picture comes by.
_LandingFor = tuple[MaterialInputName, tuple[str, ...]]


@dataclass(frozen=True)
class MaterialPicture:
    """One element of a Scene Render's `material_pictures`: a live picture an input of a material
    reads in place of its file's image or its value."""

    picture: InputPin[
        Annotated[
            Texture,
            TexturePixelFormats(CARD_VIDEO_FORMAT),
            StreamDelivery("newest"),
            Description("The picture the input reads, its latest frame each frame"),
            Label("Picture"),
        ]
    ]
    material: Annotated[
        str, Description("The material prim, by its path, such as `/Set/Looks/Screen`.")
    ] = ""
    input: Annotated[
        str,
        Description(
            "The material's input: a Preview Surface's, such as `emissiveColor`, or an image of its "
            "MaterialX document as the Scene node's contents name it, such as `screen_image:file`."
        ),
    ] = ""


@dataclass(frozen=True)
class _NewestFrame:
    """A picture's frame where it is one not read before, read as an input pin's is."""

    frame: "Texture | None"

    def read(self) -> "Texture | None":
        return self.frame

    def inbound_link_names(self) -> "list[str]":
        return ["scene"]


@dataclass(frozen=True)
class _PictureDownTheWire:
    """A live picture a Material node down the scene wire hands on, as an element of
    `material_pictures` would hold it."""

    picture: _NewestFrame
    material: str
    input: str


def materials_pictured(elements: "Iterable[Any]", scene: SceneState, prims: "Mapping[str, str]") -> "list[str]":
    """The path of each material a live picture feeds, by the `elements` of a Scene Render's
    `material_pictures` or down the wire of `scene`, whose materials `prims` holds. Another material
    like it shows no picture, so the drawing tells the two apart."""
    down_the_wire = {prims.get(material) for material, _ in scene.pictures}
    return sorted(path for path in {each.material for each in elements} | down_the_wire if path)


class PicturesDownTheWire:
    """The live pictures the materials of the arriving scene read, each frame of them landed once."""

    def __init__(self) -> None:
        self._read: "dict[MaterialInputName, tuple[str, int]]" = {}

    def elements(self, scene: SceneState, prims: "Mapping[str, str]") -> "list[_PictureDownTheWire]":
        """Each picture of `scene`'s materials, by the prim `prims` holds each material at, as the
        elements of `material_pictures` after a Scene Render's own."""
        elements: "list[_PictureDownTheWire]" = []
        read: "dict[MaterialInputName, tuple[str, int]]" = {}
        for material, picture in scene.pictures:
            path = prims.get(material)
            if path is None:
                continue
            frame, name = picture.frame, (path, picture.input)
            read[name] = (frame.surface_id, frame.timestamp_ns)
            arrived = self._read.get(name) != read[name]
            elements.append(_PictureDownTheWire(_NewestFrame(frame if arrived else None), *name))
        self._read = read
        return elements


@dataclass
class _Slot:
    """Where one element's frames land."""

    imported: ProgramImport
    #: The material input the frames landed for, and where they came from.
    landed_for: "_LandingFor | None" = None
    texture: Any = None
    #: The texture of another size drawn before this frame's, kept until the engine takes the copy.
    drawn_before: Any = None
    #: Whether a frame landed in `texture`.
    holds_a_frame: bool = False
    #: The frame this frame names, held until the engine takes the submission copying it.
    named: Any = None
    #: The newest frame named, held while the GPU still wrote it and it was not read, to be named
    #: again.
    awaited: Any = None

    def let_go(self) -> None:
        for texture in (self.texture, self.drawn_before):
            if texture is not None:
                texture.close()
        self.texture = self.drawn_before = None
        self.holds_a_frame = False

    def take(self, texture: Any) -> None:
        """Land in `texture` from this frame on, keeping the one drawn before until it has."""
        before = self.texture if self.holds_a_frame else None
        if before is None:
            self.let_go()
        self.texture, self.drawn_before, self.holds_a_frame = texture, before, False


@dataclass
class MaterialPictures:
    """The textures the pictures wired into `material_pictures` land in, one for each element."""

    _slots: "list[_Slot]" = field(
        default_factory=lambda: [
            _Slot(ProgramImport(f"material picture {slot}", CARD_VIDEO_FORMAT, ("texture_binding",)))
            for slot in range(MOST_MATERIAL_PICTURES)
        ]
    )

    def land(self, gpu: Any, elements: "list[Any]") -> "list[str]":
        """Name each element's newest frame as this frame's import, and forget the frames of one
        that is gone, is unwired, is wired from elsewhere or names another input. Answers why each picture that is not drawn is not."""
        warnings = [
            f"Scene Render draws the first {MOST_MATERIAL_PICTURES} elements of `material_pictures`, not "
            f"{element.material!r}'s {element.input}"
            for element in elements[MOST_MATERIAL_PICTURES:]
        ]
        for place, slot in enumerate(self._slots):
            element = elements[place] if place < len(elements) else None
            links = tuple(element.picture.inbound_link_names()) if element and element.material and element.input else ()
            landing_for = ((element.material, element.input), links) if element and links else None
            if landing_for != slot.landed_for:
                slot.let_go()
                slot.landed_for, slot.awaited = landing_for, None
            slot.named = None
            if element is None or landing_for is None:
                continue
            frame = element.picture.read() or slot.awaited
            if frame is None:
                continue
            size = (frame.width, frame.height)
            if slot.texture is None or (slot.texture.width, slot.texture.height) != size:
                try:
                    texture = gpu.acquire_texture(
                        *size, CARD_VIDEO_FORMAT, CARD_IMAGE_USAGE,
                        copied_into_by_a_frame_program=True, stays_in_the_node=True,
                    )
                except RuntimeError as refusal:
                    warnings.append(f"Scene Render skips a frame of {element.material!r}'s {element.input}: {refusal}")
                    slot.awaited = None
                    continue
                slot.take(texture)
            slot.named = frame
        return warnings

    def landing(self) -> CardLanding:
        """This frame's landing as its frame program runs it, as `CardImages.landing` lays out the
        cards'."""
        landing = CardLanding([], {}, {})
        for slot in self._slots:
            if slot.texture is None:
                continue
            flag = f"{slot.imported.name} lands"
            landing.copies.append(FrameCopy(slot.imported, slot.texture, CARD_LANDING_COPY, flag))
            landing.enabled[flag] = slot.named is not None
            if slot.named is not None:
                landing.imported[slot.imported] = slot.named.surface_id
        return landing

    def materials_shown_anew(self) -> "set[str]":
        """The path of each material a newer frame lands for this frame."""
        return {slot.landed_for[0][0] for slot in self._slots if slot.named is not None and slot.landed_for is not None}

    def glowing(self, numbers_of: "Callable[[str], list[int]]") -> "list[tuple[Any, int]]":
        """Each picture that is what its material's surfaces give off, and the material's number in
        the drawing, as `numbers_of` its path tells it."""
        return [
            (slot.texture, number)
            for slot in self._slots
            if slot.landed_for is not None and slot.landed_for[0][1] == GLOW_INPUT
            and slot.texture is not None and (slot.holds_a_frame or slot.named)
            for number in numbers_of(slot.landed_for[0][0])
        ]

    def landed(self, surface_id_read_by: "Callable[[ProgramImport], str | None]") -> None:
        """Keep this frame's landing, the engine having taken the submission holding its copies. A
        frame the GPU still wrote, an earlier one read in its place, is named again by the next."""
        for slot in self._slots:
            if slot.named is None:
                continue
            slot.awaited = None if surface_id_read_by(slot.imported) == slot.named.surface_id else slot.named
            slot.holds_a_frame, slot.named = True, None
            if slot.drawn_before is not None:
                slot.drawn_before.close()
                slot.drawn_before = None

    def undo_this_landing(self, name_again: bool = True) -> None:
        """Forget this frame's landing, when the frame failed before the engine took its copies.
        A texture of another size taken for it gives way to the one drawn before. With
        `name_again`, each frame named is named again where no newer one arrives."""
        for slot in self._slots:
            if slot.named is not None:
                slot.awaited, slot.named = slot.named if name_again else None, None
            if slot.drawn_before is not None:
                slot.texture.close()
                slot.texture, slot.drawn_before, slot.holds_a_frame = slot.drawn_before, None, True

    def bound_after(self, images: "list[Any]") -> "tuple[list[Any], dict[MaterialInputName, int]]":
        """`images`, the drawing's, with each picture landed after them, and the index there of the
        one each material input reads; one past the images a draw binds is left out."""
        shown = [slot for slot in self._slots if slot.texture is not None and (slot.holds_a_frame or slot.named)]
        shown = shown[: max(_native.DrawingTextures.MOST_IMAGES - len(images), 0)]
        read_by = {slot.landed_for[0]: len(images) + at for at, slot in enumerate(shown) if slot.landed_for is not None}
        return ([*images, *(slot.texture for slot in shown)] if shown else images), read_by
