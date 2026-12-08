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

Each call reports the time the node spends on it as the timing `whole frame`, and on each part of
a frame it draws under the names in `SCENE_RENDER_TIMED_PARTS`, which the graph shows in the
node's metrics averaged over the last second.
"""

from __future__ import annotations

import shutil
import struct
import tempfile
import time
import weakref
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
    Tensor,
    Texture,
    TexturePixelFormats,
    TextureToWrite,
    Transform,
    Vector3,
    log,
    node,
)

from . import _native
from .scene_render_face_points import FacePoints
from .scene_render_see_through import corners_in_order, see_through_farthest_first
from .scene_render_time_samples import CameraTimeSamplesPlayed
from .scene_render_timings import timed
from .scene_render_shaders import (
    CARD_IMAGE_SLOTS,
    FACE_POINT_COUNT_SHIFT,
    FLAG_ORTHOGRAPHIC,
    FLAG_Z_UP,
    SCENE_RENDER_COLOUR_FRAGMENT_SLANG,
    SCENE_RENDER_DEPTH_FRAGMENT_SLANG,
    SCENE_RENDER_PICK_FRAGMENT_SLANG,
    SCENE_RENDER_PUSH_CONSTANT_FORMAT,
    SCENE_RENDER_PUSH_CONSTANT_SIZE,
    SCENE_RENDER_VERTEX_SLANG,
    MOST_CARDS_MAPPED,
)
from .scene_render_card_images import (
    CARD_DEPTH_FORMAT,
    CARD_MASK_FORMAT,
    CARD_VIDEO_FORMAT,
    CardImages,
    card_slots_of,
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
            {"location": 4, "format": "r32_float", "offset": 52},
            {"location": 5, "format": "r32_float", "offset": 48},
        ],
        "input_rate": "vertex",
    }
]
#: The numpy type of each channel of the atlas, by the texture format the drawing names for it:
#: eight bits while every texture is, 16-bit floats once any is.
ATLAS_CHANNEL_TYPES = {"rgba8_unorm": numpy.uint8, "rgba16_float": numpy.float16}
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

#: The colour pass lays a camera card's shadow, and a surface whose blended material is partly
#: transparent, over what is drawn before it; everything else it draws is opaque.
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
    textures: Any,
    view: Any,
    exposure: float,
    card_slots: "tuple[int, int]" = (0, 0),
    face_point_count: int = 0,
) -> bytes:
    """The block both passes read for a picture of `textures` drawn through `view`, as
    `DrawingTextures.view` or the first part of `DrawingTextures.editor_view` hands it back,
    with `card_slots` mapping each camera card to the image slot it draws from and
    `face_point_count` the face points bound."""
    clip_columns, eye, forward, near, far, orthographic = view
    # A 32-bit float holds the exposure the shaders scale by; a larger one is as bright as any.
    exposure = min(max(exposure, 0.0), FLOAT32_LARGEST)
    flags = (
        (FLAG_ORTHOGRAPHIC if orthographic else 0)
        | (FLAG_Z_UP if textures.z_up else 0)
        | (face_point_count << FACE_POINT_COUNT_SHIFT)
    )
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


#: The index buffers a drawing is drawn through: the render's, and the editor view's, which
#: its pick pass draws through too.
INDEX_BUFFERS = ("indices", "editor indices")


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
        if held is not None and (held.width, held.height, held.format) == (
            width,
            height,
            texture_format,
        ):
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

    def _buffer(
        self,
        gpu: Any,
        name: str,
        byte_size: int,
        contents_key: Any,
        data: Callable[[], bytes],
        usage: str,
    ) -> Any:
        """A geometry buffer of `byte_size` bytes holding what `contents_key` stands for, whose
        bytes `data` makes only when they are written: the one held when it is the same size,
        written only when it holds something else, or a new one that replaces it once the GPU
        made it."""
        held = self._held.get(name)
        if held is not None and held.byte_size == byte_size:
            if self._written.get(name) != contents_key:
                held.write(data())
                self._written[name] = contents_key
            return held
        # Made before the one held is let go, so a refusal leaves it as it was; the engine frees
        # the one let go once no draw reads it.
        made = gpu.create_geometry_buffer(data(), [usage])
        self._held[name] = made
        self._written[name] = contents_key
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

    def index_buffer_for(self, name: str, textures: Any, view: Any) -> Any:
        """The index buffer `name` of `INDEX_BUFFERS`, as `upload` made it for `textures`,
        written to draw its see-through meshes farthest from `view`'s eye first. It is written
        only when that order changed, and never for a drawing with no see-through mesh."""
        held = self._held[name]
        if not textures.see_through:
            return held
        order = see_through_farthest_first(textures.see_through, view)
        # The order stands for the bytes, so `upload` writes the drawing's own order again.
        if self._written.get(name) != order:
            held.write(corners_in_order(max(textures.corner_count, 3), order))
            self._written[name] = order
        return held

    def upload(self, gpu: Any, textures: Any) -> "dict[str, Any]":
        """`textures` uploaded, as the arguments every draw of it takes but the index buffer,
        which each view takes from `index_buffer_for`; its index buffers are made in order."""
        # An empty scene draws three corners the vertex stage puts behind the camera, since a
        # draw of none is refused.
        corners = max(textures.corner_count, 3)
        vertex_bytes = corners * _native.DrawingTextures.FLOATS_PER_CORNER * 4
        # The vertices are read from the drawing only when they changed, as a drawing that only
        # moves its meshes keeps them, and they can run to many megabytes.
        vertex_buffer = self._buffer(
            gpu,
            "vertices",
            vertex_bytes,
            ("vertices", textures.vertices_generation),
            lambda: textures.vertices.ljust(vertex_bytes, b"\0"),
            "vertex",
        )
        # Made here, so a refusal leaves the last drawing drawn; each view orders its own.
        for name in INDEX_BUFFERS:
            self._buffer(
                gpu,
                name,
                corners * 4,
                ("in order", corners),
                lambda: numpy.arange(corners, dtype="<u4").tobytes(),
                "index",
            )
        records = self._float_texture(gpu, "records", textures.records, textures.record_rows)
        width, height = textures.atlas_width, textures.atlas_height
        atlas_format = textures.atlas_format
        atlas = self._texture(gpu, "atlas", width, height, atlas_format)
        if self._written.get("atlas") != textures.atlas_generation:
            write_texels_into(
                atlas, textures.atlas, width, height, ATLAS_CHANNEL_TYPES[atlas_format]
            )
            self._written["atlas"] = textures.atlas_generation
        return {
            "bindings": {
                "records": records,
                "atlas": atlas,
                "deformations": self._deformations(gpu, textures),
            },
            "vertex_buffers": [vertex_buffer],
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
        "long (7.2, 11 and 7 cm unless set), inside the temples and behind the eyes and the "
        "nose's bridge, and is as square as a head seen from above, flat at its sides and back, "
        "so glasses arms resting on the temples hide on the far side; its own "
        "transform moves it from there, turning about the anchor's point. With Face landmarks' "
        "`face_points` wired into `face_points`, it also hides what is behind the face itself, "
        "built on the GPU where the camera sees each point, so a turned head hides the far arm "
        "behind its cheek and nose."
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
    play_camera_time_samples: Input[
        Annotated[
            bool,
            Description(
                "Play the stage's camera through its transform's time samples, one time code "
                "a frame drawn, first to last and again; off, it stands at its default values."
            ),
            Label("Play camera time samples"),
        ]
    ] = Input(False),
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
    face_points: InputPin[
        Annotated[
            Tensor,
            StreamDelivery("newest"),
            Description(
                "A face's points, as a Face landmarks node's `face_points` hand them on: each "
                "head occluder under a face anchor also hides what is behind this face, its "
                "surface built on the GPU from the points, where the camera sees them"
            ),
            Label("Face points"),
        ]
    ],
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
    has a video; an element naming neither of the stage is drawn nowhere, warning once. It
    keeps the last points wired into `face_points` until new ones arrive.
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
    card_images = CardImages()
    # What every draw of this frame takes: the drawing's, with the camera cards' images bound,
    # and which image slot each card draws from.
    drawn_this_frame: "dict[str, Any]" = {}
    card_slots: "tuple[int, int]" = (0, 0)
    held_face_points = FacePoints()
    played_camera = CameraTimeSamplesPlayed()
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
        for texture, reason in textures.unreadable_textures:
            if texture not in warned_unreadable:
                warned_unreadable.add(texture)
                log.warning(
                    f"Scene Render draws without the texture it cannot read: {texture}: {reason}"
                )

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
        gpu: Any,
        view_size: "tuple[int, int]",
        constants: bytes,
        pick: Vector3,
        draw_arguments: "dict[str, Any]",
    ) -> "str | None":
        """The path of the mesh the pick pass draws at `pick`'s pixel of the editor view, drawn
        with `draw_arguments` as the colour pass draws it there; `None` where none is. Raises `RuntimeError` when the GPU
        refuses the pick target."""
        nonlocal pick_target
        if pick_target is None or (pick_target.width, pick_target.height) != view_size:
            target = gpu.acquire_texture(*view_size, PICK_TEXTURE_FORMAT, DEPTH_DRAWN_USAGE)
            if pick_target is not None:
                pick_target.close()
            pick_target = target
        pick_kernel.draw(
            **draw_arguments,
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
        constants = push_constants(
            drawing_textures, view, exposure.get(), card_slots, held_face_points.count
        )
        draw_arguments = {
            **drawn_this_frame,
            "index_buffer": uploaded.index_buffer_for("editor indices", drawing_textures, view),
        }
        target = editor_ring.next_texture_for_this_frame(gpu, *view_size)
        colour_kernel.draw(
            **draw_arguments,
            color_targets=[target],
            extent=view_size,
            push_constants=constants,
            depth_target=editor_depth_attachment,
        )
        editor_view.write(TextureToWrite.of_texture(target, SCENE_RENDER_COLOUR), timestamp_ns=ctx.time)
        pick = pick_at.get()
        if pick is not None and pick != pick_taken:
            try:
                path = mesh_drawn_at(gpu, view_size, constants, pick, draw_arguments)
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
        """Copy in the cards' newest images and take up the newest face points, and bind them
        for this frame's draws."""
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
        held_face_points.take_up(face_points.read())
        drawn_this_frame = {
            **drawn_from,
            "bindings": {
                **drawn_from["bindings"],
                **card_images.bindings(gpu),
                "face_points": held_face_points.binding(gpu),
            },
        }

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        began = time.perf_counter()
        with timed(ctx, "whole frame"):
            if draw_one_frame(ctx):
                played_camera.the_frame_was_published(began)

    def draw_one_frame(ctx: RuntimeContextLimitedAccess) -> bool:
        """Draw this frame, reporting the time each part of it takes; whether it was published."""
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
            return False
        if newest != refused and (opened is None or newest != opened.state):
            try:
                with timed(ctx, "take_up"):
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
            return False
        frame_width, frame_height = width.get(), height.get()
        gpu = ctx.gpu_limited_access
        if depth_attachment is None or (depth_attachment.width, depth_attachment.height) != (
            frame_width,
            frame_height,
        ):
            # Both are acquired before either is replaced: a refusal leaves both and skips a frame.
            try:
                new_attachment, new_drawn_depth = acquire_the_depth_targets(
                    gpu, frame_width, frame_height
                )
            except RuntimeError as refusal:
                depth_targets_refused = True
                ctx.report_not_ready(f"Scene Render cannot draw at {frame_width}x{frame_height}: {refusal}")
                return False
            if depth_targets_refused:
                depth_targets_refused = False
                if refused is None:
                    ctx.report_ready()
            for replaced in (depth_attachment, drawn_depth):
                if replaced is not None:
                    replaced.close()
            depth_attachment, drawn_depth = new_attachment, new_drawn_depth
        with timed(ctx, "cards"):
            take_up_the_cards(ctx)
        with timed(ctx, "view and index buffer"):
            camera_world = played_camera.camera_world_for_this_frame(
                play_camera_time_samples.get(), opened.stage, drawing_textures.camera_path
            )
            view = drawing_textures.view(frame_width, frame_height, opened.framed, camera_world)
            constants = push_constants(
                drawing_textures, view, exposure.get(), card_slots, held_face_points.count
            )
            draw_arguments = {
                **drawn_this_frame,
                "index_buffer": uploaded.index_buffer_for("indices", drawing_textures, view),
            }
            render_texture = render_ring.next_texture_for_this_frame(gpu, frame_width, frame_height)
            depth_texture = depth_ring.next_texture_for_this_frame(gpu, frame_width, frame_height)
        # Both passes are recorded into one submission the engine waits on once.
        with timed(ctx, "colour and depth draw"), gpu.graphics_draw_batch() as frame:
            for kernel, target in ((colour_kernel, render_texture), (depth_kernel, drawn_depth)):
                frame.draw(
                    kernel,
                    **draw_arguments,
                    color_targets=[target],
                    extent=(frame_width, frame_height),
                    push_constants=constants,
                    depth_target=depth_attachment,
                )
        with timed(ctx, "depth copy"):
            gpu.copy_surface_to_surface(drawn_depth.surface_id, depth_texture)
        render.write(TextureToWrite.of_texture(render_texture, SCENE_RENDER_COLOUR), timestamp_ns=ctx.time)
        depth.write(TextureToWrite.of_texture(depth_texture, ColorInfo()), timestamp_ns=ctx.time)
        if camera is None:
            return True
        with timed(ctx, "editor view"):
            contents = draw_the_editor_view(ctx, camera)
        if contents is not None:
            report(ctx, contents)
        return True

    return each_frame
