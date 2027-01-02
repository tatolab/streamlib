# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`SceneState`: what a Scene node's stage is opened from and what the nodes after it add, the Scene module's own
pin type, so a node it links to opens the same stage in its own process."""

from __future__ import annotations

import base64
import json
from collections.abc import Buffer
from dataclasses import asdict, dataclass, field, replace
from typing import Any, Literal, Self

from tatolab.sdk import ColorInfo, Texture, named_pin_type


#: An attribute a node drives of an object: the path of the prim holding it under the object,
#: empty for the object itself, the attribute, and its number or a `Transform`'s 16 numbers.
DrivenAttribute = tuple[str, str, "float | tuple[float, ...]"]


@dataclass(frozen=True)
class AddedObject:
    """An object a node down the scene wire adds, such as a Model node: its node's name for it,
    its file, where it is placed as a `Transform`'s 16 numbers, and whether it is drawn. One
    naming a `part`, the path of an object already in the scene, drives that object instead of
    adding its file; with no placement, an added object sits at the origin and a part keeps its
    own place, and with `None` for `visible`, a part stays hidden or shown as it is. One `instanced`, such as an Instances node's shape, is drawn as many copies, each
    where the scene's `copies` of its name put it, rather than once where it is placed. One naming
    a `material`, one of the scene's `materials` by its name, is drawn with it in place of its
    own. It `drives` attributes of the object live, such as the pose of a character's joint. Its
    file's own animation is drawn `animated_at` that second of the file's time line, or as the
    file rests with none."""

    name: str
    shape: str
    placement: "tuple[float, ...] | None"
    visible: "bool | None" = True
    part: "str | None" = None
    instanced: bool = False
    material: "str | None" = None
    drives: "tuple[DrivenAttribute, ...]" = ()
    animated_at: "float | None" = None
    #: The UUID of the node adding it, empty where it is not known.
    node: str = ""

    @classmethod
    def from_packed(cls, packed: Any) -> "AddedObject":
        name, shape, placement, visible, *rest = packed
        numbers = None if placement is None else tuple(float(number) for number in placement)
        if numbers is not None and len(numbers) != 16:
            raise ValueError(f"an added object's placement is 16 numbers, not {len(numbers)}")
        part = rest[0] if rest else None
        instanced = bool(rest[1]) if len(rest) > 1 else False
        material = str(rest[2]) if len(rest) > 2 and rest[2] is not None else None
        drives = tuple(
            (str(under), str(attribute), _wired_value_of(value))
            for under, attribute, value in (rest[3] if len(rest) > 3 else ())
        )
        animated_at = float(rest[4]) if len(rest) > 4 and rest[4] is not None else None
        return cls(
            str(name), str(shape), numbers, None if visible is None else bool(visible), None if part is None else str(part), instanced, material,
            drives, animated_at, str(rest[5]) if len(rest) > 5 else "",
        )

    @property
    def is_a_part_only_placed(self) -> bool:
        """Whether it does no more than place an object already in the scene."""
        return (
            self.part is not None and self.visible is None and self.material is None
            and not (self.instanced or self.drives) and self.animated_at is None
        )

    def packed(self) -> "list[Any]":
        placement = None if self.placement is None else list(self.placement)
        return [
            self.name, self.shape, placement, self.visible, self.part, self.instanced, self.material, list(self.drives),
            self.animated_at, self.node,
        ]


#: A value given one attribute of a material: the prim under the material that holds the attribute,
#: empty for the material itself, the attribute, and one to four numbers.
GivenMaterialValue = tuple[str, str, tuple[float, ...]]


@dataclass(frozen=True)
class PictureOfAMaterial:
    """The newest frame of a live picture an input of a material reads."""

    input: str
    frame: Texture

    @classmethod
    def from_packed(cls, packed: Any) -> "PictureOfAMaterial":
        name, frame = packed
        return cls(str(name), Texture(**{**frame, "color": ColorInfo(**frame["color"])}))

    def packed(self) -> "list[Any]":
        frame = self.frame
        fields = ("surface_id", "width", "height", "format", "timestamp_ns", "beat_tick")
        return [self.input, {**{name: getattr(frame, name) for name in fields}, "color": asdict(frame.color)}]


@named_pin_type(
    description=(
        "A material: the MaterialX document or the scene file it is of, the values given its "
        "inputs and the live pictures they read, for any object to be drawn with"
    )
)
@dataclass(frozen=True)
class MaterialState:
    """A material as a Material node hands it to the objects drawn with it, traveling as UTF-8
    JSON: `name`, its node's, the `.mtlx` document it draws through and its name there, empty for
    the document's first; or the scene file it is one of and its prim's path there, which begins
    with `/`.

    `pictures` are the frames its inputs read this frame. A state naming another frame is another
    state, so an input it is wired into takes each frame up."""

    name: str
    document: str
    material: str = ""
    values: "tuple[GivenMaterialValue, ...]" = field(default_factory=tuple)
    pictures: "tuple[PictureOfAMaterial, ...]" = field(default_factory=tuple)

    @classmethod
    def from_bytes(cls, payload: Buffer) -> Self:
        packed = json.loads(bytes(payload))
        if not isinstance(packed, list):
            raise ValueError("a MaterialState is one JSON list naming its material")
        return cls.from_packed(packed)

    def to_bytes(self) -> bytes:
        return json.dumps(self.packed(), separators=(",", ":"), allow_nan=False).encode()

    @classmethod
    def from_packed(cls, packed: Any) -> Self:
        name, document, material, values, pictures = packed
        return cls(
            str(name),
            str(document),
            str(material),
            tuple(
                (str(prim), str(attribute), tuple(float(number) for number in numbers))
                for prim, attribute, numbers in values
            ),
            tuple(PictureOfAMaterial.from_packed(picture) for picture in pictures),
        )

    def packed(self) -> "list[Any]":
        pictures = [picture.packed() for picture in self.pictures]
        return [self.name, self.document, self.material, [list(value) for value in self.values], pictures]


#: The numbers each copy of an instanced object takes: where it is, its size along each axis,
#: and its color's red, green and blue.
NUMBERS_PER_COPY = 9
#: The size of the text of a copy's label, as a font's size is counted, in the scene's units.
DEFAULT_LABEL_SIZE = 0.2


@dataclass(frozen=True)
class ObjectCopies:
    """The copies of the instanced object `name`, as an Instances node places them this frame:
    `NUMBERS_PER_COPY` little-endian 32-bit floats for each, where it is, its size along each
    axis and its color. Where copies leave from the front, as an Instances node's oldest do,
    `left` counts those that have, so a copy is known from frame to frame by `left` plus its
    place here. `labels` holds the text drawn over each copy in turn, empty for one with none, and
    may be shorter than the copies; `label_size` is that text's size in the scene's units.
    `found_at_ns` is the stamp the copies' places were written with, that of the video frame they
    were found in where the node finding them hands it on, or `None` where nothing placed them."""

    name: str
    numbers: bytes
    left: int = 0
    labels: "tuple[str, ...]" = ()
    label_size: float = DEFAULT_LABEL_SIZE
    found_at_ns: "int | None" = None

    def __post_init__(self) -> None:
        if len(self.numbers) % (4 * NUMBERS_PER_COPY):
            raise ValueError(
                f"the copies of {self.name!r} are {len(self.numbers)} bytes, not a whole number of "
                f"copies of {NUMBERS_PER_COPY} floats"
            )

    @property
    def count(self) -> int:
        """How many copies there are."""
        return len(self.numbers) // (4 * NUMBERS_PER_COPY)

    @classmethod
    def from_packed(cls, packed: "list[Any]") -> Self:
        name, numbers, left, *more = packed
        unlabeled: "list[Any]" = [(), DEFAULT_LABEL_SIZE, None]
        labels, label_size, found_at_ns = more + unlabeled[len(more) :]
        return cls(
            str(name),
            base64.b64decode(numbers),
            int(left),
            tuple(str(label) for label in labels),
            float(label_size),
            None if found_at_ns is None else int(found_at_ns),
        )

    def packed(self) -> "list[Any]":
        numbers = base64.b64encode(self.numbers).decode()
        labeled = [self.labels, self.label_size] if any(self.labels) or self.found_at_ns is not None else []
        return [self.name, numbers, self.left, *labeled, *([] if self.found_at_ns is None else [self.found_at_ns])]


#: The kinds of light a Light node adds.
type LightKind = Literal["distant", "sphere", "spot", "rect", "disk", "dome"]


@dataclass(frozen=True)
class AddedLight:
    """A light a Light node down the scene wire adds: its node's name for it, its kind, where it
    is placed and which way it faces as a `Transform`'s 16 numbers, and whether it lights the
    scene. Its `color` is linear light. It gives off as much light whatever its size.

    `width` is a sphere's, spot's or disk's diameter and a rect's side along its X, `height` a
    rect's side along its Y, `angle` how wide across the sky a distant light is seen,
    `cone_angle` how far from the way it faces a spot shines, both in degrees, and `image` the
    path of what a dome lights the scene from or a rect shines through."""

    name: str
    kind: LightKind
    placement: "tuple[float, ...] | None" = None
    visible: bool = True
    color: "tuple[float, float, float]" = (1.0, 1.0, 1.0)
    intensity: float = 1.0
    width: float = 1.0
    height: float = 1.0
    angle: float = 0.53
    cone_angle: float = 30.0
    cone_softness: float = 0.0
    casts_shadow: bool = True
    shadow_softness: float = 1.0
    image: "str | None" = None
    #: The UUID of the node adding it, empty where it is not known.
    node: str = ""

    def __post_init__(self) -> None:
        if self.placement is not None and len(self.placement) != 16:
            raise ValueError(f"an added light's placement is 16 numbers, not {len(self.placement)}")
        if len(self.color) != 3:
            raise ValueError(f"an added light's color is 3 numbers, not {len(self.color)}")

    @classmethod
    def from_packed(cls, packed: Any) -> "AddedLight":
        placement = packed.get("placement")
        return cls(
            **{
                **packed,
                "placement": None if placement is None else tuple(placement),
                "color": tuple(packed["color"]),
            }
        )


@dataclass(frozen=True)
class AddedParticles:
    """Particles a Particles node down the scene wire adds: its node's name for them, where the box they
    are born in stands as a `Transform`'s 16 numbers, and how they are born, move and look, as its inputs
    say. Their `color` is linear light. A frame draws them from these and the time alone."""

    name: str
    placement: "tuple[float, ...] | None" = None
    area: "tuple[float, float, float]" = (16.0, 8.0, 16.0)
    around_the_camera: bool = True
    count: int = 0
    lifetime: float = 1.0
    velocity: "tuple[float, float, float]" = (0.0, 0.0, 0.0)
    spread: float = 0.0
    pull: "tuple[float, float, float]" = (0.0, 0.0, 0.0)
    swirl: float = 0.0
    size: float = 0.01
    size_at_end: float = 0.01
    stretch: float = 0.0
    softness: float = 0.0
    color: "tuple[float, float, float]" = (1.0, 1.0, 1.0)
    opacity: float = 1.0
    glow: float = 0.0
    onward: float = 0.0
    splashes: float = 0.0
    splash_size: float = 0.05
    ripples: float = 0.0
    stopped_by_roofs: bool = False
    #: The UUID of the node adding them, empty where it is not known.
    node: str = ""

    def __post_init__(self) -> None:
        if self.placement is not None and len(self.placement) != 16:
            raise ValueError(f"added particles' placement is 16 numbers, not {len(self.placement)}")

    @classmethod
    def from_packed(cls, packed: Any) -> "AddedParticles":
        held: "dict[str, Any]" = {name: tuple(value) if isinstance(value, list) else value for name, value in packed.items()}
        return cls(**held)


@dataclass(frozen=True)
class SoundPlayed:
    """How a node down the scene wire, such as a World, plays a sound of the scene for now: the path of its
    `SpatialAudio` prim, how loud in place of the prim's own `gain`, and how many times as fast as its file, by a
    clock of its own. With no `pace` it goes with the scene's time, as does one that does not loop."""

    path: str
    gain: float = 1.0
    pace: "float | None" = None


@dataclass(frozen=True)
class AddedCamera:
    """A camera a Scene Camera node down the scene wire adds: its node's name for it, where it
    stands and which way it faces as a `Transform`'s 16 numbers, and how much it sees along the
    shorter side of a picture, in degrees."""

    name: str
    placement: "tuple[float, ...] | None" = None
    field_of_view: float = 40.0
    #: The UUID of the node adding it, empty where it is not known.
    node: str = ""

    def __post_init__(self) -> None:
        if self.placement is not None and len(self.placement) != 16:
            raise ValueError(f"an added camera's placement is 16 numbers, not {len(self.placement)}")

    @classmethod
    def from_packed(cls, packed: Any) -> "AddedCamera":
        placement = packed.get("placement")
        return cls(**{**packed, "placement": None if placement is None else tuple(placement)})


def _wired_value_of(packed: Any) -> "float | tuple[float, ...]":
    """A wired value as JSON holds it: a number, or a transform's numbers as a list."""
    if isinstance(packed, list):
        return tuple(float(number) for number in packed)
    return float(packed)


@named_pin_type(
    description=(
        "A Scene node's stage: the scene file it opens, its override layer, and the objects, "
        "lights, cameras and materials nodes down the wire add or drive"
    )
)
@dataclass(frozen=True)
class SceneState:
    """A Scene node's stage as a node opens it again: the scene file's path, the override layer's
    USDA text, and what the nodes down the scene wire add or drive, traveling as UTF-8 JSON.

    `copies` places the copies of each instanced object this frame, `pictures` are the frames
    its materials read, `particles` are drawn in the air over the finished light, and
    `sounds` says how some of its sounds are played. Two states that differ in them alone are equal: what the stage
    lays out is the same, so a renderer takes both up each frame without laying the stage out
    again.

    The scene file's own animation is drawn `animated_at` that second of the file's time line, or
    as the file rests with none."""

    source: str
    overrides: str = ""
    added: "tuple[AddedObject, ...]" = field(default_factory=tuple)
    copies: "tuple[ObjectCopies, ...]" = field(default_factory=tuple, compare=False)
    lights: "tuple[AddedLight, ...]" = field(default_factory=tuple)
    cameras: "tuple[AddedCamera, ...]" = field(default_factory=tuple)
    #: The materials the objects of `added` name, none holding a picture.
    materials: "tuple[MaterialState, ...]" = field(default_factory=tuple)
    animated_at: "float | None" = None
    #: The live pictures the materials read, each after its material's name.
    pictures: "tuple[tuple[str, PictureOfAMaterial], ...]" = field(default_factory=tuple, compare=False)
    particles: "tuple[AddedParticles, ...]" = field(default_factory=tuple, compare=False)
    sounds: "tuple[SoundPlayed, ...]" = field(default_factory=tuple, compare=False)

    def holding(self, material: MaterialState) -> "SceneState":
        """This scene with `material` for its objects to name, and the frames it reads."""
        return replace(
            self,
            materials=(
                *(each for each in self.materials if each.name != material.name), replace(material, pictures=())
            ),
            pictures=(
                *(each for each in self.pictures if each[0] != material.name),
                *((material.name, picture) for picture in material.pictures),
            ),
        )

    @classmethod
    def from_bytes(cls, payload: Buffer) -> Self:
        packed = json.loads(bytes(payload))
        if not isinstance(packed, dict) or not isinstance(packed.get("source"), str):
            raise ValueError("a SceneState is one JSON object naming its `source`")
        return cls(
            source=packed["source"],
            overrides=str(packed.get("overrides", "")),
            added=tuple(AddedObject.from_packed(object_) for object_ in packed.get("added", [])),
            copies=tuple(ObjectCopies.from_packed(copies) for copies in packed.get("copies", [])),
            materials=tuple(MaterialState.from_packed(material) for material in packed.get("materials", [])),
            pictures=tuple(
                (str(material), PictureOfAMaterial.from_packed(picture))
                for material, picture in packed.get("pictures", [])
            ),
            lights=tuple(AddedLight.from_packed(light) for light in packed.get("lights", [])),
            cameras=tuple(AddedCamera.from_packed(camera) for camera in packed.get("cameras", [])),
            particles=tuple(AddedParticles.from_packed(particles) for particles in packed.get("particles", [])),
            sounds=tuple(SoundPlayed(**sound) for sound in packed.get("sounds", [])),
            animated_at=None if packed.get("animated_at") is None else float(packed["animated_at"]),
        )

    def to_bytes(self) -> bytes:
        return json.dumps(
            {
                "source": self.source,
                "overrides": self.overrides,
                **({"added": [object_.packed() for object_ in self.added]} if self.added else {}),
                **({"copies": [copies.packed() for copies in self.copies]} if self.copies else {}),
                **({"lights": [asdict(light) for light in self.lights]} if self.lights else {}),
                **({"particles": [asdict(particles) for particles in self.particles]} if self.particles else {}),
                **({"sounds": [asdict(sound) for sound in self.sounds]} if self.sounds else {}),
                **({"cameras": [asdict(camera) for camera in self.cameras]} if self.cameras else {}),
                **({"materials": [material.packed() for material in self.materials]} if self.materials else {}),
                **({} if self.animated_at is None else {"animated_at": self.animated_at}),
                **(
                    {"pictures": [[material, picture.packed()] for material, picture in self.pictures]}
                    if self.pictures
                    else {}
                ),
            },
            separators=(",", ":"),
            allow_nan=False,
        ).encode()
