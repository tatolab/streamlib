# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`SceneRender`: a Scene node's stage drawn from its camera, with its lights and materials, into
a colour picture and a depth picture, and into an editor view from a view camera an editor
steers, with the prim drawn at a point of that view picked.

The node opens the same stage the Scene node linked to it holds, from the `SceneState` it sends,
in its own process: a change of the override layer is made on the open stage without reading the
scene file again, and each attribute a wire drives is driven the same way. Each change lays the
stage's drawing out again as the vertices and textures its shaders read, and every frame draws
the whole scene in one draw for each picture.
"""

from __future__ import annotations

import shutil
import struct
import tempfile
import weakref
from collections import deque
from dataclasses import dataclass
from typing import Annotated, Any, Callable

import numpy

from tatolab.stream import (
    ColorInfo,
    Description,
    Input,
    InputPin,
    Label,
    NodeOutputTextureRing,
    NumberRange,
    OutputPin,
    PinGroup,
    RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Texture,
    TexturePixelFormats,
    TextureToWrite,
    Transform,
    Vector3,
    log,
    node,
)

from . import _native
from .scene_render_shaders import (
    CARD_IMAGE_SLOTS,
    FLAG_ORTHOGRAPHIC,
    FLAG_Z_UP,
    SCENE_RENDER_COLOUR_FRAGMENT_SLANG,
    SCENE_RENDER_DEPTH_FRAGMENT_SLANG,
    SCENE_RENDER_PICK_FRAGMENT_SLANG,
    SCENE_RENDER_PUSH_CONSTANT_FORMAT,
    SCENE_RENDER_PUSH_CONSTANT_SIZE,
    SCENE_RENDER_VERTEX_SLANG,
    MOST_CARDS_MAPPED,
    card_binding_names,
    pack_card_slots,
)
from .scene_state import SceneState

__all__ = ["SceneRender"]

RENDER_TEXTURE_FORMAT = "rgba8_unorm"
DEPTH_TEXTURE_FORMAT = "r32_float"
#: The records texture: four floats a texel.
DATA_TEXTURE_FORMAT = "rgba32_float"
#: One corner in the vertex buffer, as `DrawingTextures.vertices` lays it out: its position and
#: its mesh's index, its normal, its texture coordinates, its triangle's front, and the index of
#: its mesh's point it is at.
VERTEX_INPUT = [
    {
        "stride": 4 * _native.DrawingTextures.FLOATS_PER_CORNER,
        "attributes": [
            {"location": 0, "format": "rgba32_float", "offset": 0},
            {"location": 1, "format": "rgb32_float", "offset": 16},
            {"location": 2, "format": "rg32_float", "offset": 28},
            {"location": 3, "format": "rgb32_float", "offset": 36},
            {"location": 4, "format": "r32_float", "offset": 48},
        ],
        "input_rate": "vertex",
    }
]
ATLAS_TEXTURE_FORMAT = "rgba8_unorm"
#: Drawn into, then read by the next node in its own process.
DRAWN_AND_SAMPLED_USAGE = ["render_attachment", "texture_binding"]
#: The depth picture is drawn into a target of this node's own, since a device may have no
#: render-target layout another process can import for `r32_float`, then copied into a texture
#: of the usage a depth picture crosses processes with, as Estimate depth hands its own on.
DEPTH_DRAWN_USAGE = ["render_attachment", "texture_binding"]
DEPTH_HANDED_ON_USAGE = ["storage_binding", "texture_binding"]
SAMPLED_USAGE = ["texture_binding"]
DEPTH_ATTACHMENT_FORMAT = "depth32_float"
#: The pick pass draws each pixel's mesh, its index plus one, into a target of this format,
#: whose one pixel under the pick is read back.
PICK_TEXTURE_FORMAT = "r32_float"
DEPTH_ATTACHMENT_USAGE = ["depth_attachment"]

#: A camera card's images, as the nodes that make them write them: its video, its mask and
#: its depth picture.
CARD_VIDEO_FORMAT = "rgba8_unorm"
CARD_MASK_FORMAT = "r8_unorm"
CARD_DEPTH_FORMAT = "r32_float"
CARD_IMAGE_FORMATS = (CARD_VIDEO_FORMAT, CARD_MASK_FORMAT, CARD_DEPTH_FORMAT)
CARD_IMAGE_KINDS = ("video", "mask", "depth")

#: How many of a card's newest video frames are kept for its mask to catch up with: a mask
#: comes from a model that reads the same frame, so it arrives later than the frame does, and
#: the card shows the frame the mask was found in.
CARD_VIDEO_FRAMES_HELD = 8

#: The colour pass lays a camera card's shadow over what it falls on; everything else it draws
#: is opaque.
COLOUR_BLEND = {
    "src_color_factor": "src_alpha",
    "dst_color_factor": "one_minus_src_alpha",
    "src_alpha_factor": "one",
    "dst_alpha_factor": "one_minus_src_alpha",
}

#: The colour picture: the shader writes sRGB-encoded values into a unorm texture.
SCENE_RENDER_COLOUR = ColorInfo(primaries="bt709", transfer="srgb", range="full")

#: The largest finite 32-bit float.
FLOAT32_LARGEST = float(numpy.finfo(numpy.float32).max)

#: How often a Scene Render draws a frame.
SCENE_RENDER_INTERVAL_MS = 16

#: The row a Scene Render reports while it draws an editor view, holding what an editor draws a
#: gizmo over that view with.
EDITOR_VIEW_ROW_PATH = "/EditorView"
EDITOR_VIEW_ROW_KIND = "EditorView"


class _OpenedStage:
    """A stage the node opened from a `SceneState`, and the scratch folder it reads its layers
    from, removed once the stage is dropped."""

    def __init__(self, state: SceneState) -> None:
        folder = tempfile.mkdtemp(prefix="tatolab-scene-render-")
        self._remove_the_folder = weakref.finalize(self, shutil.rmtree, folder, True)
        try:
            self.stage = _native.SceneStage(state.source, state.overrides, folder)
        except BaseException:
            self._remove_the_folder()
            raise
        self.state = SceneState(state.source, state.overrides)
        # The box a stage without a camera is framed around: its first drawing's, kept while
        # the stage is open so a moved prim shows moved instead of the camera following it.
        self.framed: Any = None

    def follow(self, state: SceneState) -> None:
        """Make the open stage what `state` says: its override layer replaced and each attribute
        driven, or let go of, as `state` drives it. Raises `ValueError` for an override layer
        that does not open, keeping the one it had.

        A new override layer lets go of every driven value first, so each is driven again over
        what the new layer holds, as the Scene node drives it over a stage it opens again."""
        wanted = {(prim, attribute): value for prim, attribute, value in state.driven}
        if state.overrides != self.state.overrides:
            self.stage.replace_overrides(state.overrides)
            let_go = [(prim, attribute) for prim, attribute, _ in self.state.driven]
        else:
            let_go = [
                (prim, attribute)
                for prim, attribute, _ in self.state.driven
                if (prim, attribute) not in wanted
            ]
        for prim, attribute in let_go:
            self.stage.stop_driving(prim, attribute)
        driven: "list[tuple[str, str, float | tuple[float, ...]]]" = []
        for (prim, attribute), value in wanted.items():
            try:
                self.stage.drive(prim, attribute, value)
            except ValueError:
                # The Scene node warns about an attribute no number drives.
                continue
            driven.append((prim, attribute, value))
        self.state = SceneState(state.source, state.overrides, tuple(driven))


def push_constants(
    textures: Any, view: Any, exposure: float, card_slots: "tuple[int, int]" = (0, 0)
) -> bytes:
    """The block both passes read for a picture of `textures` drawn through `view`, as
    `DrawingTextures.view` or the first part of `DrawingTextures.editor_view` hands it back,
    with `card_slots` mapping each camera card to the image slot it draws from."""
    clip_columns, eye, forward, near, far, orthographic = view
    # A 32-bit float holds the exposure the shaders scale by; a larger one is as bright as any.
    exposure = min(max(exposure, 0.0), FLOAT32_LARGEST)
    flags = (FLAG_ORTHOGRAPHIC if orthographic else 0) | (FLAG_Z_UP if textures.z_up else 0)
    return struct.pack(
        SCENE_RENDER_PUSH_CONSTANT_FORMAT,
        *clip_columns,
        *eye,
        textures.light_count,
        *forward,
        textures.first_material_texel,
        textures.first_light_texel,
        near,
        far,
        flags,
        exposure,
        textures.corner_count,
        *card_slots,
    )


def write_texels_into(handle: Any, data: bytes, width: int, rows: int, dtype: Any) -> None:
    """Write `data`, `rows` rows of `width` four-component texels of `dtype`, into `handle`."""
    handle.lock(read_only=False)
    try:
        handle.as_numpy()[:rows, :width] = numpy.frombuffer(data, dtype=dtype).reshape(
            rows, width, 4
        )
    finally:
        handle.unlock()


class _UploadedDrawing:
    """The vertex and index buffers and the records and atlas textures one drawing is uploaded
    into, each kept while the next drawing's fits the same size, and written again only when
    what it holds changed: a moved prim writes the records alone."""

    def __init__(self) -> None:
        self._held: "dict[str, Any]" = {}
        # What each held texture or buffer was last written with: its bytes, or the atlas's
        # generation.
        self._written: "dict[str, Any]" = {}

    def _texture(self, gpu: Any, name: str, width: int, height: int, texture_format: str) -> Any:
        held = self._held.get(name)
        if held is not None and (held.width, held.height) == (width, height):
            return held
        if held is not None:
            # Forgotten before it is closed, so an acquisition that is refused leaves no closed
            # texture behind to be handed out again.
            del self._held[name]
            self._written.pop(name, None)
            held.close()
        held = gpu.acquire_texture(width, height, texture_format, SAMPLED_USAGE)
        self._held[name] = held
        self._written.pop(name, None)
        return held

    def _buffer(self, gpu: Any, name: str, data: bytes, usage: str) -> Any:
        """A geometry buffer holding `data`: the one held when it is the same size, or a new one
        that replaces it once the GPU made it."""
        held = self._held.get(name)
        if held is not None and held.byte_size == len(data):
            if self._written.get(name) != data:
                held.write(data)
                self._written[name] = data
            return held
        # Made before the one held is let go, so a refusal leaves it as it was; the engine frees
        # the one let go once no draw reads it.
        made = gpu.create_geometry_buffer(data, [usage])
        self._held[name] = made
        self._written[name] = data
        return made

    def forget_what_was_written(self) -> None:
        """Write everything again at the next upload, as after one that failed part way
        through writing over what the drawing before reads."""
        self._written.clear()

    def _float_texture(self, gpu: Any, name: str, texels: bytes, rows: int) -> Any:
        width = _native.DrawingTextures.DATA_TEXTURE_WIDTH
        held = self._texture(gpu, name, width, rows, DATA_TEXTURE_FORMAT)
        if self._written.get(name) != texels:
            write_texels_into(held, texels, width, rows, numpy.float32)
            self._written[name] = texels
        return held

    def _deformations(self, gpu: Any, textures: Any) -> Any:
        """The deformations texture, written only when the drawing's blend shapes or skins
        changed: its texels are read from the drawing only then, as they can run to many
        megabytes."""
        width = _native.DrawingTextures.DATA_TEXTURE_WIDTH
        rows = textures.deformation_rows
        held = self._texture(gpu, "deformations", width, rows, DATA_TEXTURE_FORMAT)
        if self._written.get("deformations") != textures.deformations_generation:
            write_texels_into(held, textures.deformations, width, rows, numpy.float32)
            self._written["deformations"] = textures.deformations_generation
        return held

    def upload(self, gpu: Any, textures: Any) -> "dict[str, Any]":
        """`textures` uploaded, as the arguments every draw of it takes."""
        # An empty scene draws three corners the vertex stage puts behind the camera, since a
        # draw of none is refused.
        corners = max(textures.corner_count, 3)
        floats_per_corner = _native.DrawingTextures.FLOATS_PER_CORNER
        vertices = textures.vertices.ljust(corners * floats_per_corner * 4, b"\0")
        vertex_buffer = self._buffer(gpu, "vertices", vertices, "vertex")
        indices = numpy.arange(corners, dtype="<u4").tobytes()
        index_buffer = self._buffer(gpu, "indices", indices, "index")
        records = self._float_texture(gpu, "records", textures.records, textures.record_rows)
        width, height = textures.atlas_width, textures.atlas_height
        atlas = self._texture(gpu, "atlas", width, height, ATLAS_TEXTURE_FORMAT)
        if self._written.get("atlas") != textures.atlas_generation:
            write_texels_into(atlas, textures.atlas, width, height, numpy.uint8)
            self._written["atlas"] = textures.atlas_generation
        return {
            "bindings": {
                "records": records,
                "atlas": atlas,
                "deformations": self._deformations(gpu, textures),
            },
            "vertex_buffers": [vertex_buffer],
            "index_buffer": index_buffer,
            "index_type": "uint32",
            "index_count": corners,
        }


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


class _CardImages:
    """The textures each image slot's newest frames are copied into, which the passes read,
    and the stand-ins bound where a slot has none: an empty video, a mask that shows
    everything and a depth picture that is all far. A slot with a mask shows the video frame
    its newest mask was found in, not the newest video frame."""

    def __init__(self) -> None:
        self._rings = [
            [
                NodeOutputTextureRing(
                    image_format, SAMPLED_USAGE, depth=CARD_VIDEO_FRAMES_HELD if kind == "video" else 1
                )
                for image_format, kind in zip(CARD_IMAGE_FORMATS, CARD_IMAGE_KINDS)
            ]
            for _ in range(CARD_IMAGE_SLOTS)
        ]
        self._newest: "list[list[Any]]" = [[None] * 3 for _ in range(CARD_IMAGE_SLOTS)]
        # Each slot's newest video frames, oldest first, each with its timestamp: the ring
        # rotates through as many textures, so each stays as it was copied until it leaves.
        self._videos_held: "list[deque[tuple[int, Any]]]" = [
            deque(maxlen=CARD_VIDEO_FRAMES_HELD) for _ in range(CARD_IMAGE_SLOTS)
        ]
        # The timestamp of each slot's newest mask.
        self._mask_timestamps: "list[int | None]" = [None] * CARD_IMAGE_SLOTS
        # The card prim each slot's frames were landed for, so a slot whose element names
        # another card shows none of the frames landed for the one before.
        self._landed_for: "list[str | None]" = [None] * CARD_IMAGE_SLOTS
        self._stand_ins: "list[Any] | None" = None

    def _stand_ins_for(self, gpu: Any) -> "list[Any]":
        if self._stand_ins is None:
            stand_ins = [gpu.acquire_texture(1, 1, image_format, SAMPLED_USAGE) for image_format in CARD_IMAGE_FORMATS]
            # An empty video, a mask that shows everything and a depth picture that is all far.
            for stand_in, fill in zip(stand_ins, (0, 255, 0.0)):
                stand_in.lock(read_only=False)
                try:
                    stand_in.as_numpy()[...] = fill
                finally:
                    stand_in.unlock()
            self._stand_ins = stand_ins
        return self._stand_ins

    def land(self, gpu: Any, elements: "list[Any]") -> "list[str]":
        """Copy each slot's newest frames in, and forget the frames of a slot no element holds
        or whose element names another card. Returns why each frame the GPU refused to copy in
        was skipped; the slot keeps the frame before it."""
        refused: "list[str]" = []
        for slot in range(CARD_IMAGE_SLOTS):
            element = elements[slot] if slot < len(elements) else None
            prim = element.prim if element is not None else None
            if prim != self._landed_for[slot]:
                self._newest[slot] = [None] * 3
                self._videos_held[slot].clear()
                self._mask_timestamps[slot] = None
                self._landed_for[slot] = prim
            if element is None or not prim:
                # No element, or one just added whose card is not named yet: it waits quietly.
                continue
            for index, pin in enumerate((element.video, element.mask, element.depth)):
                frame = pin.read()
                if frame is None:
                    continue
                try:
                    landing = self._rings[slot][index].next_texture_for_this_frame(gpu, frame.width, frame.height)
                    gpu.copy_surface_to_surface(frame.surface_id, landing)
                except RuntimeError as refusal:
                    refused.append(f"Scene Render skips a frame of {element.prim!r}'s {CARD_IMAGE_KINDS[index]}: {refusal}")
                    continue
                self._newest[slot][index] = landing
                if index == 0:
                    self._videos_held[slot].append((frame.timestamp_ns, landing))
                elif index == 1:
                    self._mask_timestamps[slot] = frame.timestamp_ns
            if self._videos_held[slot]:
                self._newest[slot][0] = video_found_in(self._videos_held[slot], self._mask_timestamps[slot])
        return refused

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


def video_found_in(videos_held: "deque[tuple[int, Any]]", mask_timestamp: "int | None") -> Any:
    """The video frame a card shows out of `videos_held`, oldest first: the one its newest mask
    was found in, so the mask cuts out the person where the frame shows them. Without a mask,
    the newest frame; where that frame was not read, the newest one before it; and where the
    mask is older than every frame held, the oldest."""
    if mask_timestamp is None:
        return videos_held[-1][1]
    found = videos_held[0][1]
    for timestamp, video in videos_held:
        if timestamp > mask_timestamp:
            break
        found = video
    return found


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


@node.meta(
    category="3D",
    description=(
        "Draw a Scene node's stage into a picture, from the stage's camera, with its lights and "
        "its USD Preview Surface or glTF materials and their textures. Link a Scene node's "
        "`stage` to its `scene`.\n\n"
        "A stage without a camera is framed whole, from its front; one without lights is lit "
        "softly all around, with a key light from above the camera, and stays framed where it "
        "first opened, so moving a prim of the Scene node shows it moved in the next frame.\n\n"
        "`depth` is how near each pixel is, 1 at the near side of the box around the scene "
        "and 0 at its far side, linear in inverse distance as Estimate depth writes it; the "
        "background is 0.\n\n"
        "While `view_camera` holds a camera, as Studio sets it while a Scene view is open, "
        "`editor_view` draws the stage from that camera too, and `render` and `depth` stay as "
        "they are. The node then reports an `EditorView` row in its contents: the editor view's "
        "`view` and `projection` matrices, the prim `pick_at` last picked, and the prim "
        "`view_prim` names, each with its pivot and its axes in the stage, each axis as long as "
        "the prim's transform scales it.\n\n"
        "A `CameraCard` prim stands a live video in the scene: add an element to `cards`, name "
        "the card prim in it, and wire its `video`, and a `mask` to cut out what shows, as "
        "Segment body parts' `person`, and a `depth` picture, as Estimate depth's, to push it "
        "into relief. The card stands on its origin, its `height` tall (1.7 unless set) and as "
        "wide as its video, facing +Z (-Y in a Z-up stage); its nearest part comes `relief` "
        "toward its front (0.15 unless set), and unless `castShadow` is false it casts a shadow "
        "on the ground it stands on, from the scene's first light or the key light. Wire those "
        "through the Scene node's `prim_inputs`. The first four elements of `cards` are drawn, "
        "for the first eight camera cards and backgrounds of the stage.\n\n"
        "For a face filter, a `CameraBackground` prim named in an element of `cards` draws its "
        "`video` behind everything, as tall as the picture. A `FaceAnchor` prim moves what is "
        "under it with the head a Face landmarks node sees: wire its `head_transform` into "
        "an element of the Scene node's `prim_inputs` as the `transform` of the anchor's "
        "`headTransform`. The anchor sits at the point of the face its `attachment` names, "
        "`noseBridge`, `noseTip`, `forehead`, `chin`, `mouth`, `leftEye`, `rightEye` or "
        "`headCenter` (unless set), where the stage's camera sees it, so a face filter needs a "
        "camera in its stage; give that camera the "
        "63 degrees tall field of view Face landmarks sees through, so props land on the face "
        "in the background. With no face in sight, the anchor holds where it last was. A "
        "`HeadOccluder` prim under the anchor hides what is behind the head, such as the arms "
        "of glasses, and is not drawn itself: it sits just behind the head's centre, `radii` "
        "long (7.6, 11 and 7 cm unless set), just inside the temples and behind the eyes and "
        "the nose's bridge, so glasses arms resting on the temples hide on the far side; its own "
        "transform moves it from there, turning about the anchor's point."
    ),
)
@node(execution="continuous", interval_ms=SCENE_RENDER_INTERVAL_MS)
def SceneRender(
    *,
    scene: InputPin[
        Annotated[
            SceneState,
            StreamDelivery("newest"),
            Description("The stage of the Scene node to draw"),
        ]
    ],
    width: Input[
        Annotated[int, NumberRange(minimum=1), Description("The picture's width in pixels.")]
    ] = Input(1280),
    height: Input[
        Annotated[int, NumberRange(minimum=1), Description("The picture's height in pixels.")]
    ] = Input(720),
    exposure: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0),
            Description("How much the light reaching the camera is scaled by; 1 leaves it."),
        ]
    ] = Input(1.0),
    view_camera: Input[
        Annotated[
            Transform,
            Description(
                "The world transform of a camera an editor steers, facing its -Z with its +Y up, "
                "as a USD camera does; while it is set, `editor_view` draws the stage from it."
            ),
            Label("View camera"),
        ]
        | None
    ] = Input(None),
    view_field_of_view: Input[
        Annotated[
            float,
            NumberRange(minimum=1.0, maximum=179.0),
            Description("The view camera's vertical field of view, in degrees."),
        ]
    ] = Input(45.0),
    view_width: Input[
        Annotated[int, NumberRange(minimum=1), Description("The editor view's width in pixels.")]
    ] = Input(1280),
    view_height: Input[
        Annotated[int, NumberRange(minimum=1), Description("The editor view's height in pixels.")]
    ] = Input(720),
    pick_at: Input[
        Annotated[
            Vector3,
            Description(
                "A point of the editor view to pick the prim drawn at: `x` and `y` in pixels "
                "from its top left, and `z` a number changed with each pick, which the report "
                "of the prim picked repeats."
            ),
        ]
        | None
    ] = Input(None),
    view_prim: Input[
        Annotated[
            str,
            Description(
                "The path of a prim whose pivot and axes the editor view's report holds, as "
                "an editor draws a gizmo on the prim selected."
            ),
        ]
        | None
    ] = Input(None),
    cards: PinGroup[CameraCardImages],
    render: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(RENDER_TEXTURE_FORMAT),
            Description("The scene drawn from its camera, over transparent black"),
            Label("Render"),
        ]
    ],
    depth: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(DEPTH_TEXTURE_FORMAT),
            Description(
                "How near each pixel is, 1 at the near side of the box around the scene, 0 at its far side"
            ),
            Label("Depth"),
        ]
    ],
    editor_view: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(RENDER_TEXTURE_FORMAT),
            Description("The scene drawn from the view camera, while one is set"),
            Label("Editor view"),
        ]
    ],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Opens the stage each `SceneState` names, follows each change of its override layer and
    driven attributes on the open stage, and draws it every frame into `render` and `depth`.

    Until a state arrives the node reports itself not ready and draws nothing. While the one
    that arrived cannot be opened or followed, it reports itself not ready, saying why, and
    draws on the last stage it could follow, if it had one.

    While `view_camera` is set it also draws `editor_view` and reports the `EditorView` row; a
    GPU that refuses the editor view's depth target skips that view alone, warning once. A new
    `pick_at` draws the pick pass, which drops what the colour pass drops, and reads back the
    mesh drawn at its pixel.

    Each frame copies in the newest images wired into each of the first four elements of
    `cards`, and draws each camera card or background an element names from its images once it
    has a video; an element naming neither of the stage is drawn nowhere, warning once.
    """
    kernel_arguments: "dict[str, Any]" = {
        "vertex_source": SCENE_RENDER_VERTEX_SLANG,
        "push_constant_size": SCENE_RENDER_PUSH_CONSTANT_SIZE,
        "vertex_input": VERTEX_INPUT,
        "depth_test": "less",
        "cull_mode": "none",
    }
    colour_kernel = ctx.gpu_full_access.create_graphics_kernel(
        color_attachment_formats=[RENDER_TEXTURE_FORMAT],
        fragment_source=SCENE_RENDER_COLOUR_FRAGMENT_SLANG,
        color_blend=COLOUR_BLEND,
        label="scene-render-colour",
        **kernel_arguments,
    )
    depth_kernel = ctx.gpu_full_access.create_graphics_kernel(
        color_attachment_formats=[DEPTH_TEXTURE_FORMAT],
        fragment_source=SCENE_RENDER_DEPTH_FRAGMENT_SLANG,
        label="scene-render-depth",
        **kernel_arguments,
    )
    pick_kernel = ctx.gpu_full_access.create_graphics_kernel(
        color_attachment_formats=[PICK_TEXTURE_FORMAT],
        fragment_source=SCENE_RENDER_PICK_FRAGMENT_SLANG,
        label="scene-render-pick",
        **kernel_arguments,
    )
    render_ring = NodeOutputTextureRing(RENDER_TEXTURE_FORMAT, DRAWN_AND_SAMPLED_USAGE)
    depth_ring = NodeOutputTextureRing(DEPTH_TEXTURE_FORMAT, DEPTH_HANDED_ON_USAGE)
    editor_ring = NodeOutputTextureRing(RENDER_TEXTURE_FORMAT, DRAWN_AND_SAMPLED_USAGE)
    editor_depth_attachment: Any = None
    pick_target: Any = None
    # The editor view's size the GPU last refused a depth target at, which the node warned about.
    editor_size_refused: "tuple[int, int] | None" = None
    # The last `pick_at` taken, and what it picked: its request number and the path drawn there.
    pick_taken: "Vector3 | None" = None
    picked: "tuple[float, str | None] | None" = None
    # The contents last reported: the `EditorView` row, or `None` for none.
    reported: "list[dict[str, Any]] | None" = None
    uploaded = _UploadedDrawing()
    opened: "_OpenedStage | None" = None
    drawing_textures: Any = None
    # What every draw of the drawing takes: its bindings, and its vertex and index buffers.
    drawn_from: "dict[str, Any]" = {}
    card_images = _CardImages()
    # What every draw of this frame takes: the drawing's, with the camera cards' images bound,
    # and which image slot each card draws from.
    drawn_this_frame: "dict[str, Any]" = {}
    card_slots: "tuple[int, int]" = (0, 0)
    warned_cards: "set[str]" = set()
    depth_attachment: Any = None
    drawn_depth: Any = None
    # Whether the GPU refused the depth targets at the frame's size, which the node reported.
    depth_targets_refused = False
    # The newest state that arrived, and the last one that could not open, which is not tried
    # again until another arrives.
    newest: "SceneState | None" = None
    refused: "SceneState | None" = None
    # The last state drawn whole.
    drawn: "SceneState | None" = None
    warned_unreadable: "set[str]" = set()
    warned_unplaced: "set[tuple[str, str]]" = set()

    def take_up(ctx: RuntimeContextLimitedAccess, state: SceneState) -> None:
        """Draw `state` from now on, or raise and keep drawing what was drawn before."""
        nonlocal opened, drawing_textures, drawn_from
        if opened is None or opened.state.source != state.source:
            following = _OpenedStage(state)
        else:
            following = opened
        # The state the open stage held, followed again should the new one not be drawn, so the
        # prims it places for the editor view are where the picture shows them.
        kept = following.state if following is opened else None
        following.follow(state)
        try:
            textures = following.stage.drawing_textures()
            framed = following.framed if following.framed is not None else textures.bounds
            try:
                uploaded_drawing = uploaded.upload(ctx.gpu_limited_access, textures)
            except Exception:
                # The upload may have written part of the new drawing over what the last one
                # reads, so that is written again from the last one.
                uploaded.forget_what_was_written()
                if drawing_textures is not None:
                    try:
                        drawn_from = uploaded.upload(ctx.gpu_limited_access, drawing_textures)
                    except RuntimeError:
                        drawing_textures = None
                raise
        except Exception:
            if kept is not None:
                following.follow(kept)
            raise
        # Everything is in hand: the stage, its drawing and what it is drawn from change together.
        opened, drawing_textures, drawn_from = following, textures, uploaded_drawing
        opened.framed = framed
        for texture in textures.unreadable_textures:
            if texture not in warned_unreadable:
                warned_unreadable.add(texture)
                log.warning(f"Scene Render draws without the texture it cannot read: {texture}")

    def acquire_the_depth_targets(gpu: Any, frame_width: int, frame_height: int) -> "tuple[Any, Any]":
        """The depth attachment and the target depth is drawn into, at the frame's size; raises
        `RuntimeError`, holding neither, when the GPU refuses either."""
        attachment = gpu.acquire_texture(
            frame_width, frame_height, DEPTH_ATTACHMENT_FORMAT, DEPTH_ATTACHMENT_USAGE
        )
        try:
            return attachment, gpu.acquire_texture(
                frame_width, frame_height, DEPTH_TEXTURE_FORMAT, DEPTH_DRAWN_USAGE
            )
        except BaseException:
            attachment.close()
            raise

    def mesh_drawn_at(
        gpu: Any, view_size: "tuple[int, int]", constants: bytes, pick: Vector3
    ) -> "str | None":
        """The path of the mesh the pick pass draws at `pick`'s pixel of the editor view, as the
        colour pass draws it there; `None` where none is. Raises `RuntimeError` when the GPU
        refuses the pick target."""
        nonlocal pick_target
        if pick_target is None or (pick_target.width, pick_target.height) != view_size:
            target = gpu.acquire_texture(*view_size, PICK_TEXTURE_FORMAT, DEPTH_DRAWN_USAGE)
            if pick_target is not None:
                pick_target.close()
            pick_target = target
        pick_kernel.draw(
            **drawn_this_frame,
            color_targets=[pick_target],
            extent=view_size,
            push_constants=constants,
            depth_target=editor_depth_attachment,
        )
        column = min(max(int(pick.x), 0), view_size[0] - 1)
        row = min(max(int(pick.y), 0), view_size[1] - 1)
        pick_target.lock(read_only=True)
        try:
            # A one-channel texture reads as rows of single numbers.
            drawn = float(pick_target.as_numpy()[row, column])
        finally:
            pick_target.unlock()
        index = round(drawn) - 1
        return drawing_textures.path_of_mesh(index) if index >= 0 else None

    def placement_of(path: "str | None") -> "dict[str, Any]":
        """The prim at `path` with its pivot and axes as the open stage places it; `None` for
        each where `path` names no prim with a transform of its own."""
        placed = None
        if path is not None and opened is not None:
            try:
                placed = opened.stage.pivot_and_axes_of(path)
            except ValueError as refusal:
                if (path, str(refusal)) not in warned_unplaced:
                    warned_unplaced.add((path, str(refusal)))
                    log.warning(f"Scene Render cannot place {path} for its gizmo: {refusal}")
        return {
            "path": path,
            "pivot": list(placed[0]) if placed is not None else None,
            "axes": [list(axis) for axis in placed[1]] if placed is not None else None,
        }

    def draw_the_editor_view(
        ctx: RuntimeContextLimitedAccess, camera: Transform
    ) -> "list[dict[str, Any]] | None":
        """Draw `editor_view` from `camera` and take up a new `pick_at`, handing back the
        contents to report; `None` where the GPU refuses the view's depth target."""
        nonlocal editor_depth_attachment, editor_size_refused, pick_taken, picked
        gpu = ctx.gpu_limited_access
        view_size = (view_width.get(), view_height.get())
        if editor_depth_attachment is None or (
            editor_depth_attachment.width,
            editor_depth_attachment.height,
        ) != view_size:
            try:
                attachment = gpu.acquire_texture(
                    *view_size, DEPTH_ATTACHMENT_FORMAT, DEPTH_ATTACHMENT_USAGE
                )
            except RuntimeError as refusal:
                if editor_size_refused != view_size:
                    editor_size_refused = view_size
                    log.warning(
                        f"Scene Render cannot draw its editor view at {view_size[0]}x{view_size[1]}: {refusal}"
                    )
                return None
            if editor_depth_attachment is not None:
                editor_depth_attachment.close()
            editor_depth_attachment, editor_size_refused = attachment, None
        camera_numbers = list(camera.numbers)
        field_of_view = view_field_of_view.get()
        view, view_matrix, projection_matrix = drawing_textures.editor_view(
            *view_size, camera_numbers, field_of_view
        )
        constants = push_constants(drawing_textures, view, exposure.get(), card_slots)
        target = editor_ring.next_texture_for_this_frame(gpu, *view_size)
        colour_kernel.draw(
            **drawn_this_frame,
            color_targets=[target],
            extent=view_size,
            push_constants=constants,
            depth_target=editor_depth_attachment,
        )
        editor_view.write(TextureToWrite.of_texture(target, SCENE_RENDER_COLOUR), timestamp_ns=ctx.time)
        pick = pick_at.get()
        if pick is not None and pick != pick_taken:
            try:
                path = mesh_drawn_at(gpu, view_size, constants, pick)
            except RuntimeError as refusal:
                # Not taken, so the next frame picks again.
                log.warning(f"Scene Render cannot pick in its editor view: {refusal}")
            else:
                pick_taken, picked = pick, (pick.z, path)
        properties: "dict[str, Any]" = {
            "view": view_matrix,
            "projection": projection_matrix,
            "width": view_size[0],
            "height": view_size[1],
        }
        if picked is not None:
            request, path = picked
            properties["picked"] = {"request": request, **placement_of(path)}
        shown_path = view_prim.get()
        if shown_path is not None:
            properties["shown"] = placement_of(shown_path)
        return [{"path": EDITOR_VIEW_ROW_PATH, "kind": EDITOR_VIEW_ROW_KIND, "properties": properties}]

    def report(ctx: RuntimeContextLimitedAccess, contents: "list[dict[str, Any]] | None") -> None:
        nonlocal reported
        if contents != reported:
            ctx.report_contents(contents)  # pyright: ignore[reportArgumentType]
            reported = contents

    def take_up_the_cards(ctx: RuntimeContextLimitedAccess) -> None:
        """Copy in the cards' newest images, and bind them for this frame's draws."""
        nonlocal drawn_this_frame, card_slots
        gpu = ctx.gpu_limited_access
        elements = list(cards.get())
        for refusal in card_images.land(gpu, elements):
            if refusal not in warned_cards:
                warned_cards.add(refusal)
                log.warning(refusal)
        card_paths = list(drawing_textures.card_paths)
        for index, element in enumerate(elements):
            if not element.prim:
                # Just added, its card not named yet.
                continue
            if index >= CARD_IMAGE_SLOTS:
                warning = f"Scene Render draws the first {CARD_IMAGE_SLOTS} elements of `cards`, not {element.prim!r}"
            elif element.prim not in card_paths:
                warning = (
                    f"Scene Render's `cards` names {element.prim!r}, which is no camera card or "
                    "camera background of its scene"
                )
            elif card_paths.index(element.prim) >= MOST_CARDS_MAPPED:
                warning = (
                    f"Scene Render draws the first {MOST_CARDS_MAPPED} camera cards and "
                    f"backgrounds of its scene, not {element.prim!r}"
                )
            else:
                continue
            if warning not in warned_cards:
                warned_cards.add(warning)
                log.warning(warning)
        card_slots = card_slots_of(card_paths, elements, card_images.has_video)
        drawn_this_frame = {
            **drawn_from,
            "bindings": {**drawn_from["bindings"], **card_images.bindings(gpu)},
        }

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal newest, opened, refused, drawn, depth_attachment, drawn_depth
        nonlocal depth_targets_refused, pick_taken, picked
        camera = view_camera.get()
        if camera is None:
            # Let go of the editor view first, whatever keeps this frame from drawing.
            pick_taken, picked = None, None
            report(ctx, None)
        arrived = scene.read()
        if isinstance(arrived, SceneState):
            newest = arrived
        if newest is None:
            ctx.report_not_ready(
                "Scene Render has no scene to draw. To fix: link a Scene node's `stage` to its "
                "`scene`"
            )
            return
        if newest != refused and (opened is None or newest != opened.state):
            try:
                take_up(ctx, newest)
            except (ValueError, LookupError, RuntimeError) as failure:
                # A RuntimeError is the GPU refusing a texture the drawing needs.
                refused = newest
                ctx.report_not_ready(f"Scene Render cannot open its scene: {failure}")
            else:
                refused, drawn = None, newest
                ctx.report_ready()
        elif refused is not None and newest == drawn:
            # Back to the state drawn last, which the open stage still draws.
            refused = None
            ctx.report_ready()
        if opened is None or drawing_textures is None:
            return
        frame_width, frame_height = width.get(), height.get()
        gpu = ctx.gpu_limited_access
        if depth_attachment is None or (depth_attachment.width, depth_attachment.height) != (
            frame_width,
            frame_height,
        ):
            # Both are acquired before either is replaced, so a refusal leaves the pair as it
            # was, skips this frame, and the next frame tries again.
            try:
                new_attachment, new_drawn_depth = acquire_the_depth_targets(
                    gpu, frame_width, frame_height
                )
            except RuntimeError as refusal:
                depth_targets_refused = True
                ctx.report_not_ready(f"Scene Render cannot draw at {frame_width}x{frame_height}: {refusal}")
                return
            if depth_targets_refused:
                depth_targets_refused = False
                if refused is None:
                    ctx.report_ready()
            for replaced in (depth_attachment, drawn_depth):
                if replaced is not None:
                    replaced.close()
            depth_attachment, drawn_depth = new_attachment, new_drawn_depth
        take_up_the_cards(ctx)
        constants = push_constants(
            drawing_textures,
            drawing_textures.view(frame_width, frame_height, opened.framed),
            exposure.get(),
            card_slots,
        )
        render_texture = render_ring.next_texture_for_this_frame(gpu, frame_width, frame_height)
        depth_texture = depth_ring.next_texture_for_this_frame(gpu, frame_width, frame_height)
        for kernel, target in ((colour_kernel, render_texture), (depth_kernel, drawn_depth)):
            kernel.draw(
                **drawn_this_frame,
                color_targets=[target],
                extent=(frame_width, frame_height),
                push_constants=constants,
                depth_target=depth_attachment,
            )
        gpu.copy_surface_to_surface(drawn_depth.surface_id, depth_texture)
        render.write(TextureToWrite.of_texture(render_texture, SCENE_RENDER_COLOUR), timestamp_ns=ctx.time)
        depth.write(TextureToWrite.of_texture(depth_texture, ColorInfo()), timestamp_ns=ctx.time)
        if camera is None:
            return
        contents = draw_the_editor_view(ctx, camera)
        if contents is not None:
            report(ctx, contents)

    return each_frame
