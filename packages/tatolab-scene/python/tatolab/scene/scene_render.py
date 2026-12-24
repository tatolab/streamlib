# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`SceneRender`: a Scene node's stage drawn from its camera, with its lights and materials, into
a color picture and a depth picture, and into an editor view from a view camera an editor
steers, with the prim drawn at a point of that view picked.

The node opens the same stage the Scene node linked to it holds, from the `SceneState` it sends,
in its own process: a change of the override layer is made on the open stage without reading the
scene file again, and each attribute a wire drives is driven the same way. Each change lays the
stage's drawing out again as the vertices and textures its shaders read, and every frame draws
the whole scene in one draw for each pass of a picture, its passes submitted together as
`scene_render_frame_passes` lays them out. Its most powerful lights cast soft shadows, read from
an atlas `scene_render_shadows` draws ahead of those passes once for each drawing taken up. The light
a dome sends is dimmed where the scene hides the sky, by the ambient occlusion
`scene_render_occlusion` finds after the depth and normals pass, and a shiny surface reflects the
rest of the scene in place of the dome where `scene_render_reflections` finds it in the picture.
A rect or disk light lights
from its whole face, through the table `scene_render_area_lights` holds. The stage camera's
picture is anti-aliased and blooms between its color pass and its tone map, as
`scene_render_finish` draws it.

Each call reports the time the node spends on it as the timing `whole frame`, and on each part of
a frame it draws under the names in `SCENE_RENDER_TIMED_PARTS`, which the graph shows in the
node's metrics averaged over the last second.
"""

from __future__ import annotations

import time
from typing import Annotated, Any, Callable

from tatolab.sdk import (
    ColorInfo,
    Description,
    FinishOff,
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
from tatolab.sdk.color_config import DEFAULT_DISPLAY, DEFAULT_VIEW

from . import _native
from .scene_render_area_lights import AreaLightTable
from .scene_render_images import IMAGE_SAMPLERS, ImageKernels, textures_drawn_without
from .scene_render_environment import SPECULAR_BINDING, TRILINEAR, EnvironmentKernels, EnvironmentLight
from .scene_render_face_points import FacePoints
from .scene_render_finish import PictureFinish
from .scene_render_card_shadows import CardShadows
from .scene_render_light_wrap import LightWrap
from .scene_render_card_view import CardsThroughTheView
from .scene_render_frame_passes import (
    BEHIND_THE_GLASS,
    CARD_LIGHT,
    CARD_LIGHT_FORMAT,
    DEPTH_ATTACHMENT,
    DRAWN_AND_READ_USAGE,
    HDR_COLOR,
    HDR_COLOR_FORMAT,
    NEARNESS,
    NORMALS,
    NORMALS_FORMAT,
    SHOWN_AS_IT_ARRIVES,
    SHOWN_AS_IT_ARRIVES_FORMAT,
    VIDEO_LIGHT,
    VIDEO_LIGHT_FORMAT,
    FinishedLight,
    FramePass,
    PassTargets,
    ProgramTargets,
    create_tone_map_kernel,
    draw_the_passes,
    passes_drawn_of_a_frame,
    report_the_passes,
    tone_map_pass,
)
from .scene_render_frame_laid_out import THE_FRAME, FrameInputs, FrameKernels, FrameParts, lay_out_the_frame
from .scene_render_frame_laid_out import color_pass as scene_color_pass
from .scene_render_frame_program import (
    PerFrame,
    ProgramDeclarationRefused,
    ProgramExport,
    ProgramTextureRefused,
    SceneFrameProgram,
)
from .scene_render_opened_stage import OpenedStage
from .scene_render_uploaded_drawing import UploadedDrawing
from .scene_render_occlusion import AmbientOcclusion, occlusion_radius
from .scene_render_reflections import SceneReflections
from .scene_render_materialx import MaterialXMaterials
from .scene_render_shadows import SHADOW_ATLAS_BINDING, SHADOW_ATLAS_FORMAT, SHADOW_ATLAS_SAMPLER, Shadows
from .scene_render_time_samples import CameraTimeSamplesPlayed
from .scene_render_timings import RECORD_EACH_FRAME_DESCRIPTION, EachFrameRecorded, timed
from .scene_render_card_slots import CARD_IMAGE_SLOTS, MOST_CARDS_MAPPED
from .scene_render_shaders import SCENE_RENDER_COLOR_FRAGMENT_SLANG, SCENE_RENDER_DEPTH_FRAGMENT_SLANG
from .scene_render_shaders import SCENE_RENDER_PICK_FRAGMENT_SLANG, SCENE_RENDER_PUSH_CONSTANT_SIZE, SCENE_RENDER_VERTEX_SLANG
from .scene_render_shadow_shaders import SCENE_RENDER_SHADOW_FRAGMENT_SLANG, SCENE_RENDER_SHADOW_VERTEX_SLANG
from .scene_render_card_images import CameraCardImages, CardImages, card_slots_of
from .scene_render_instances import CopiesDrawn
from .scene_render_push_constants import push_constants
from .scene_render_targets import (
    COLOR_BLEND,
    DEPTH_ATTACHMENT_FORMAT,
    DEPTH_ATTACHMENT_USAGE,
    DEPTH_DRAWN_USAGE,
    DEPTH_HANDED_ON_USAGE,
    DEPTH_TEXTURE_FORMAT,
    DRAWN_AND_SAMPLED_USAGE,
    PICK_TEXTURE_FORMAT,
    RENDER_TEXTURE_FORMAT,
    SCENE_LINEAR_COLOR,
    SCENE_LINEAR_FORMAT,
    SCENE_RENDER_COLOR,
    VERTEX_INPUT,
)
from .scene_state import SceneState

__all__ = ["SceneRender"]

#: The row a Scene Render reports while it draws an editor view, holding what an editor draws a
#: gizmo over that view with.
EDITOR_VIEW_ROW_PATH = "/EditorView"
EDITOR_VIEW_ROW_KIND = "EditorView"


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
        "toward its front (0.15 unless set), and unless `castShadow` is false it casts a soft "
        "shadow of its cut-out onto the set from each light that casts one, keeping "
        "`shadowStrength` (1) of the light. Its video is matched to the set by its `exposure` in stops (0), `whiteBalance`, the color "
        "temperature it was shot under in kelvin (6504, lower cools it), and `tint` (white). Wire those "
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
        "of glasses, and is not drawn itself: it sits just behind the head's center, `radii` "
        "long (7.2, 11 and 7 cm unless set), inside the temples and behind the eyes and the "
        "nose's bridge, and is as square as a head seen from above, flat at its sides and back, "
        "so glasses arms resting on the temples hide on the far side; its own "
        "transform moves it from there, turning about the anchor's point. With Face landmarks' "
        "`face_points` wired into `face_points`, it also hides what is behind the face itself, "
        "built on the GPU where the camera sees each point, so a turned head hides the far arm "
        "behind its cheek and nose.\n\n"
        "`scene_linear` holds a camera card's video as `render` shows it, taken back through the "
        "inverse of `shown_through_view` on `shown_on_display` in the project's OCIO config, so "
        "an Output transform through that view gives the presenter back as they arrived."
    ),
)
@node(execution="continuous")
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
    record_each_frame: Input[Annotated[bool, Description(RECORD_EACH_FRAME_DESCRIPTION), Label("Record each frame")]] = Input(False),
    ambient_occlusion: Input[
        Annotated[
            bool, FinishOff(False),
            Description(
                "Dim the light the dome and the soft all-around light send where the scene "
                "around a surface hides the sky from it, as in creases and under furniture."
            ),
            Label("Ambient occlusion"),
        ]
    ] = Input(True),
    reflections: Input[
        Annotated[
            bool, FinishOff(False),
            Description(
                "Let shiny surfaces reflect the rest of the scene the picture shows, sharp when "
                "smooth and blurred when rough, and the dome where it shows nothing to reflect."
            ),
            Label("Reflections"),
        ]
    ] = Input(True),
    anti_aliasing: Input[
        Annotated[
            bool, FinishOff(False),
            Description(
                "Smooth edges and thin shapes by blending each frame, drawn a fraction of a "
                "pixel apart, into the frames before."
            ),
            Label("Anti-aliasing"),
        ]
    ] = Input(True),
    bloom: Input[
        Annotated[bool, FinishOff(False), Description("Let light brighter than `bloom_threshold` glow around itself."), Label("Bloom")]
    ] = Input(True),
    bloom_strength: Input[
        Annotated[float, NumberRange(minimum=0.0), Description("How strongly bright light glows."), Label("Bloom strength")]
    ] = Input(0.1),
    bloom_threshold: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0),
            Description(
                "How bright light must be, after `exposure`, to glow, 1 being white; 3 unless "
                "set, so the light sources glow and what they light does not."
            ),
            Label("Bloom threshold"),
        ]
    ] = Input(3.0),
    light_wrap: Input[
        Annotated[
            float, FinishOff(0.0),
            NumberRange(minimum=0.0),
            Description("How strongly the set's light spills onto the edges of a camera card; 0 for none."),
            Label("Light wrap"),
        ]
    ] = Input(0.5),
    shown_on_display: Input[
        Annotated[
            str,
            Description(
                "The display `scene_linear` is shown on, by its name in the project's OCIO config, "
                "as the Output transform it is linked to names it"
            ),
            Label("Shown on display"),
        ]
    ] = Input(DEFAULT_DISPLAY),
    shown_through_view: Input[
        Annotated[
            str,
            Description(
                "The view onto that display `scene_linear` is shown through, so a camera card "
                "comes out of it as its video arrived"
            ),
            Label("Shown through view"),
        ]
    ] = Input(DEFAULT_VIEW),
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
    scene_linear: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(SCENE_LINEAR_FORMAT),
            Description(
                "The same picture before it is tone mapped: the light reaching the camera, scaled "
                "by `exposure`, in 16-bit float, named as Linear Rec.709. Link it to an Output "
                "transform to take it to a display through an OCIO view"
            ),
            Label("Scene linear"),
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
    draws on the last stage it could follow, if it had one. A frame whose program the engine
    refuses to declare draws nothing and reports the node not ready, saying why, warning once
    for each such frame's layout, which is declared again only after
    `DECLARATION_RETRIED_AFTER_FRAMES` frames of it.

    Each picture is drawn into a 16-bit float target and tone mapped into the 8-bit sRGB one
    handed on, by `exposure` and the Khronos PBR Neutral curve, so light brighter than white rolls
    off instead of clipping; a camera card's video is shown as it arrives. The stage camera's
    picture is anti-aliased over the frames and glows where it is brighter than
    `bloom_threshold` before the tone map, as `scene_render_finish` draws it; a GPU that refuses
    either's pictures draws without it, warning once for the size.

    While `view_camera` is set it also draws `editor_view` and reports the `EditorView` row; a
    GPU that refuses the editor view's targets skips that view alone, warning once. A new
    `pick_at` draws the pick pass, which drops what the color pass drops, and reads back the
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
        "samplers": IMAGE_SAMPLERS,
    }
    color_kernel = ctx.gpu_full_access.create_graphics_kernel(
        color_attachment_formats=[HDR_COLOR_FORMAT, SHOWN_AS_IT_ARRIVES_FORMAT, VIDEO_LIGHT_FORMAT],
        fragment_source=SCENE_RENDER_COLOR_FRAGMENT_SLANG,
        color_blend=COLOR_BLEND,
        label="scene-render-color",
        **{
            **kernel_arguments,
            "samplers": {
                **kernel_arguments["samplers"],
                SPECULAR_BINDING: TRILINEAR,
                SHADOW_ATLAS_BINDING: SHADOW_ATLAS_SAMPLER,
            },
        },
    )
    depth_kernel = ctx.gpu_full_access.create_graphics_kernel(
        color_attachment_formats=[DEPTH_TEXTURE_FORMAT, NORMALS_FORMAT],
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
    # What a picture's light is drawn into before the tone map: its depth attachment, the light,
    # the share of it shown as it arrives and that video's light.
    light_targets = {
        DEPTH_ATTACHMENT: (DEPTH_ATTACHMENT_FORMAT, DEPTH_ATTACHMENT_USAGE),
        HDR_COLOR: (HDR_COLOR_FORMAT, DRAWN_AND_READ_USAGE),
        SHOWN_AS_IT_ARRIVES: (SHOWN_AS_IT_ARRIVES_FORMAT, DRAWN_AND_READ_USAGE),
        VIDEO_LIGHT: (VIDEO_LIGHT_FORMAT, DRAWN_AND_READ_USAGE),
    }
    editor_targets = PassTargets(light_targets)
    # The stage camera's picture adds the depth and normals pass's targets, its nearness copied
    # out as the `depth` picture: held by its frame program at the picture's size, made ahead of
    # every part's, so the program holds them first.
    frame_targets = ProgramTargets(
        {
            DEPTH_ATTACHMENT: light_targets[DEPTH_ATTACHMENT],
            NEARNESS: (DEPTH_TEXTURE_FORMAT, DEPTH_DRAWN_USAGE),
            NORMALS: (NORMALS_FORMAT, DRAWN_AND_READ_USAGE),
            HDR_COLOR: light_targets[HDR_COLOR],
            SHOWN_AS_IT_ARRIVES: light_targets[SHOWN_AS_IT_ARRIVES],
            VIDEO_LIGHT: light_targets[VIDEO_LIGHT],
            CARD_LIGHT: (CARD_LIGHT_FORMAT, DRAWN_AND_READ_USAGE),
            BEHIND_THE_GLASS: light_targets[HDR_COLOR],
        }
    )
    tone_map_kernel = create_tone_map_kernel(ctx.gpu_full_access, RENDER_TEXTURE_FORMAT)
    shadows = Shadows(
        ctx.gpu_full_access.create_graphics_kernel(
            color_attachment_formats=[SHADOW_ATLAS_FORMAT],
            fragment_source=SCENE_RENDER_SHADOW_FRAGMENT_SLANG,
            label="scene-render-shadows",
            **{**kernel_arguments, "vertex_source": SCENE_RENDER_SHADOW_VERTEX_SLANG},
        )
    )
    card_shadows = CardShadows(ctx.gpu_full_access, kernel_arguments)
    materialx = MaterialXMaterials(kernel_arguments)
    image_kernels = ImageKernels(ctx.gpu_full_access)
    area_light_table = AreaLightTable(ctx.gpu_full_access)
    occlusion = AmbientOcclusion(ctx.gpu_full_access)
    scene_reflections = SceneReflections(ctx.gpu_full_access)
    finish = PictureFinish(ctx.gpu_full_access)
    wrap = LightWrap(ctx.gpu_full_access)
    environment_light = EnvironmentLight(EnvironmentKernels(ctx.gpu_full_access))
    scene_linear_kernel = create_tone_map_kernel(ctx.gpu_full_access, SCENE_LINEAR_FORMAT, scene_linear=True)
    cards_through_the_view = CardsThroughTheView(ctx.project_directory)
    render_ring = NodeOutputTextureRing(RENDER_TEXTURE_FORMAT, DRAWN_AND_SAMPLED_USAGE)
    scene_linear_ring = NodeOutputTextureRing(SCENE_LINEAR_FORMAT, DRAWN_AND_SAMPLED_USAGE)
    depth_ring = NodeOutputTextureRing(DEPTH_TEXTURE_FORMAT, DEPTH_HANDED_ON_USAGE)
    editor_ring = NodeOutputTextureRing(RENDER_TEXTURE_FORMAT, DRAWN_AND_SAMPLED_USAGE)
    pick_target: Any = None
    # The editor view's size the GPU last refused a depth target at, which the node warned about.
    editor_size_refused: "tuple[int, int] | None" = None
    # The last `pick_at` taken, and what it picked: its request number, the path drawn there and
    # the copy of an instanced object it is.
    pick_taken: "Vector3 | None" = None
    picked: "tuple[float, str | None, int | None] | None" = None
    # The contents last reported: the `EditorView` row, or `None` for none.
    reported: "list[dict[str, Any]] | None" = None
    uploaded = UploadedDrawing(image_kernels)
    opened: "OpenedStage | None" = None
    drawing_textures: Any = None
    # What every draw of the drawing takes: its bindings, and its vertex and index buffers.
    drawn_from: "dict[str, Any]" = {}
    card_images = CardImages()
    instanced_copies = CopiesDrawn()
    # The stage camera's frame, declared once as a frame program and run each frame from what
    # that frame changes, which exports its pictures through the rings.
    frame_program = SceneFrameProgram("scene render")
    frame_kernels = FrameKernels(color_kernel, depth_kernel, tone_map_kernel, scene_linear_kernel)
    frame_parts = FrameParts(
        shadows, card_shadows, occlusion, scene_reflections, finish, wrap, materialx, instanced_copies, cards_through_the_view,
        environment_light, frame_targets, ProgramExport(render_ring), ProgramExport(scene_linear_ring),
        ProgramExport(depth_ring),
    )
    # Whether bloom was turned on. From then on the program holds bloom's chain for good, its
    # memory kept while bloom is off, and an enable flag and a selector turn it on and off with no
    # declaration.
    bloom_held = False
    # What every draw of this frame takes: the drawing's, with the camera cards' images bound,
    # and which image slot each card draws from.
    drawn_this_frame: "dict[str, Any]" = {}
    # What the color pass binds beside them: the light of the scene's dome light.
    lit_by: "dict[str, Any]" = {}
    card_slots: "tuple[int, int]" = (0, 0)
    held_face_points = FacePoints()
    played_camera = CameraTimeSamplesPlayed()
    frames_recorded = EachFrameRecorded()
    warned_cards: "set[str]" = set()
    # Whether the GPU refused the frame's targets at its size, or its program's declaration, which
    # the node reported.
    frame_refused = False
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
        nonlocal opened, drawing_textures, drawn_from, lit_by
        if opened is None or opened.state.source != state.source:
            following = OpenedStage(state)
        else:
            following = opened
        # The state the open stage held, followed again should the new one not be drawn, so the
        # prims it places for the editor view are where the picture shows them.
        kept = following.state if following is opened else None
        # A state that only moves prims places the meshes of the drawing drawn last again.
        changed_values = (
            following.values_alone_changed_by(state) if following is opened and drawing_textures is not None else None
        )
        try:
            following.follow(state)
            textures = None
            if changed_values is not None:
                textures = following.stage.drawing_textures_with_moved_prims(drawing_textures, changed_values)
            if textures is None:
                textures = following.stage.drawing_textures()
            framed = following.framed if following.framed is not None else textures.bounds
            try:
                uploaded_drawing = uploaded.upload(ctx.gpu_limited_access, textures)
                # Its views are written only once their texture is in hand, so a refusal leaves
                # the last drawing's in place.
                shadowed_by = card_shadows.take_up(ctx.gpu_limited_access, textures, shadows)
                area_lit_by = area_light_table.binding(ctx.gpu_limited_access)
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
            except BaseException:
                # A frame dropped at the frames-in-flight budget submits nothing from the fill
                # dropped on, so the next frame uploads the newest state again, even the one drawn.
                uploaded.forget_what_was_written()
                raise
        except BaseException:
            # The state followed is given back, so the next frame takes the new one up again.
            if kept is not None:
                following.follow(kept)
            raise
        # Everything is in hand: the stage, its drawing and what it is drawn from change together.
        opened, drawing_textures, drawn_from = following, textures, uploaded_drawing
        lit_by = {
            **environment_light.bindings(ctx.gpu_limited_access, textures),
            **shadowed_by,
            **area_lit_by,
        }
        opened.framed = framed
        for texture, why in textures_drawn_without(textures):
            if texture not in warned_unreadable:
                warned_unreadable.add(texture)
                log.warning(f"Scene Render draws without the texture {why}: {texture}")

    def mesh_drawn_at(
        gpu: Any,
        view_size: "tuple[int, int]",
        constants: bytes,
        pick: Vector3,
        draw_arguments: "dict[str, Any]",
    ) -> "tuple[str | None, int | None]":
        """The path of the mesh the pick pass draws at `pick`'s pixel of the editor view, drawn
        with `draw_arguments` as the color pass draws it there, and which copy of an instanced
        object it is, from 0; `None` for each where none is. Raises `RuntimeError` when the GPU
        refuses the pick target."""
        nonlocal pick_target
        if pick_target is None or (pick_target.width, pick_target.height) != view_size:
            target = gpu.acquire_texture(*view_size, PICK_TEXTURE_FORMAT, DEPTH_DRAWN_USAGE, stays_in_the_node=True)
            if pick_target is not None:
                pick_target.close()
            pick_target = target
        draw_the_passes(
            gpu,
            instanced_copies.with_the_copies(
                FramePass(
                    "pick",
                    pick_kernel,
                    {
                        **draw_arguments,
                        "color_targets": [pick_target],
                        "extent": view_size, "push_constants": constants,
                        "depth_target": editor_targets[DEPTH_ATTACHMENT],
                    },
                )
            ),
            pass_times=frames_recorded.pass_times, times_reported=False,
        )
        column = min(max(int(pick.x), 0), view_size[0] - 1)
        row = min(max(int(pick.y), 0), view_size[1] - 1)
        pick_target.lock(read_only=True)
        try:
            # The mesh drawn there plus one, then the copy of it plus one.
            drawn, copy = (float(number) for number in pick_target.as_numpy()[row, column][:2])
        finally:
            pick_target.unlock()
        index = round(drawn) - 1
        if index < 0:
            return None, None
        return drawing_textures.path_of_mesh(index), (round(copy) - 1 if copy >= 1.0 else None)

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
        nonlocal editor_size_refused, pick_taken, picked
        gpu = ctx.gpu_limited_access
        view_size = (view_width.get(), view_height.get())
        try:
            editor_targets.fit(gpu, *view_size)
        except RuntimeError as refusal:
            if editor_size_refused != view_size:
                editor_size_refused = view_size
                log.warning(
                    f"Scene Render cannot draw its editor view at {view_size[0]}x{view_size[1]}: {refusal}"
                )
            return None
        editor_size_refused = None
        view, view_matrix, projection_matrix = drawing_textures.editor_view(
            *view_size, list(camera.numbers), view_field_of_view.get()
        )
        constants = push_constants(drawing_textures, view, card_slots, held_face_points.count)
        draw_arguments = {
            **drawn_this_frame,
            # A pass list binds the points themselves, which the frame program imports.
            "bindings": {**drawn_this_frame["bindings"], "face_points": held_face_points.binding_in_a_pass_list(gpu)},
            "index_buffer": uploaded.index_buffer_for("editor indices", drawing_textures, view),
        }
        target = editor_ring.next_texture_for_this_frame(gpu, *view_size)
        draw_the_passes(
            gpu,
            [
                *instanced_copies.with_the_copies(
                    color_pass(editor_targets, view_size, constants, draw_arguments,
                               {**occlusion.binding(gpu, False), **scene_reflections.binding(gpu)})
                ),
                tone_map_pass(
                    tone_map_kernel,
                    target,
                    view_size,
                    exposure.get(),
                    (FinishedLight.drawn_into(editor_targets), editor_targets[HDR_COLOR], 0.0, editor_targets[HDR_COLOR], 0.0),
                    environment_light.backdrop(gpu, view),
                ),
            ],
            pass_times=frames_recorded.pass_times, times_reported=False,  # The stage camera's picture reports these.
        )
        editor_view.write(TextureToWrite.of_texture(target, SCENE_RENDER_COLOR), timestamp_ns=ctx.time)
        pick = pick_at.get()
        if pick is not None and pick != pick_taken:
            try:
                path, copy = mesh_drawn_at(gpu, view_size, constants, pick, draw_arguments)
            except RuntimeError as refusal:
                # Not taken, so the next frame picks again.
                log.warning(f"Scene Render cannot pick in its editor view: {refusal}")
            else:
                pick_taken, picked = pick, (pick.z, path, copy)
        properties: "dict[str, Any]" = {
            "view": view_matrix,
            "projection": projection_matrix,
            "width": view_size[0],
            "height": view_size[1],
        }
        if picked is not None:
            request, path, copy = picked
            properties["picked"] = {
                "request": request,
                **placement_of(path),
                **({"copy": copy} if copy is not None else {}),
            }
        shown_path = view_prim.get()
        if shown_path is not None:
            properties["shown"] = placement_of(shown_path)
        return [{"path": EDITOR_VIEW_ROW_PATH, "kind": EDITOR_VIEW_ROW_KIND, "properties": properties}]

    def color_pass(
        targets: PassTargets,
        extent: "tuple[int, int]",
        constants: bytes,
        draw_arguments: "dict[str, Any]",
        occluded_and_reflected_by: "dict[str, Any]",
    ) -> FramePass:
        """The pass drawing the scene's light into `targets`, with the dome light's light, the
        shadows, the area lights' table, and the ambient occlusion and reflections
        `occluded_and_reflected_by` holds bound beside `draw_arguments`."""
        return scene_color_pass(
            color_kernel, targets, extent, constants, draw_arguments, {**lit_by, **occluded_and_reflected_by}
        )

    def the_part_was_refused(part: str, extent: "tuple[int, int]", reason: str) -> None:
        """Warn, through the part's own log, that the frame is drawn without `part` at `extent`
        for `reason`, once for the size."""
        if part == AmbientOcclusion.PART:
            occlusion.refused(extent, reason)
        elif part == SceneReflections.PART:
            scene_reflections.refused(extent, reason)
        elif part == LightWrap.PART:
            wrap.refused(extent, reason)
        else:
            finish.refused(part, extent, reason)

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
            try:
                published = draw_one_frame(ctx)
            except BaseException as failure:
                # A frame dropped for want of room is no `Exception`: its cards' frames are sound.
                card_images.undo_this_landing(name_again=not isinstance(failure, Exception))
                raise
            if not published:
                # A frame that drew nothing ran none of the copies its landing planned.
                card_images.undo_this_landing()
                return
            frames_recorded.published(
                began, played_camera.time_code, record_each_frame.get(), held_face_points.count
            )
            played_camera.the_frame_was_published()

    def draw_one_frame(ctx: RuntimeContextLimitedAccess) -> bool:
        """Draw this frame, reporting the time each part of it takes; whether it was published."""
        nonlocal newest, opened, refused, drawn, frame_refused, pick_taken, picked, bloom_held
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
        if newest != refused and (opened is None or newest != opened.state or uploaded.must_be_uploaded_again):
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
        extent = (frame_width, frame_height)
        gpu = ctx.gpu_limited_access
        bloom_held = bloom_held or bloom.get()
        # The parts drawn this frame: each turned on, the frame program holding what it draws
        # into while it is; one turned off is let go of with the declaration that leaves it out.
        wanted = {THE_FRAME}
        wanted |= {AmbientOcclusion.PART} if ambient_occlusion.get() else set()
        wanted |= {SceneReflections.PART} if reflections.get() else set()
        wanted |= {PictureFinish.ANTI_ALIASING} if anti_aliasing.get() else set()
        wanted |= {PictureFinish.BLOOM} if bloom_held else set()
        wanted |= {LightWrap.PART} if light_wrap.get() > 0 else set()
        if not reflections.get():
            scene_reflections.turned_off(finish)
        if not anti_aliasing.get():
            finish.turned_off_anti_aliasing()
        with timed(ctx, "cards"):
            take_up_the_cards(ctx)
        with timed(ctx, "view and index buffer"):
            placed = instanced_copies.take_up(gpu, drawing_textures, opened.state.added, newest.copies, shadows.tiles)
            if placed and shadows.tiles:
                # The copies cast their shadows where they are now.
                shadows.stale = True
            # Every draw of the scene reads its instance's row after its corners.
            drawn_this_frame["vertex_buffers"] = [*drawn_from["vertex_buffers"], instanced_copies.instances_buffer]
            camera_world = played_camera.camera_world_for_this_frame(
                play_camera_time_samples.get(), opened.stage, drawing_textures.camera_path
            )
            view = drawing_textures.view(frame_width, frame_height, opened.framed, camera_world)
            constants = PerFrame(push_constants(drawing_textures, view, card_slots, held_face_points.count))
            draw_arguments = {
                **drawn_this_frame,
                "index_buffer": uploaded.index_buffer_for("indices", drawing_textures, view),
            }
        frame_inputs = FrameInputs(
            extent, view, drawing_textures, draw_arguments, constants, card_slots, held_face_points.count, lit_by,
            card_images.landing(), exposure.get(), bloom.get(), bloom_strength.get(), bloom_threshold.get(),
            light_wrap.get(), shown_on_display.get(), shown_through_view.get(), occlusion_radius(opened.framed),
            reflections.get(), held_face_points.frames_imported(),
        )
        passes_began = time.perf_counter()
        # The passes in the order they draw, one frame of the program, submitted once:
        # the shadows first, only in the frame after a change was taken up. The color pass
        # clears the depth attachment the depth and normals pass drew, since a surface partly
        # see-through is drawn there and hides nothing behind it. A part whose textures the
        # engine cannot hold is drawn without, warned about once for the size. A frame whose
        # program's declaration is refused draws nothing, warned about once for its structure.
        drawn_without: "set[str]" = set()
        with timed(ctx, "frame passes"):
            while True:
                plan, drawn_with = lay_out_the_frame(gpu, frame_kernels, frame_parts, wanted - drawn_without, frame_inputs)
                opened_at = time.perf_counter()
                try:
                    ran = frame_program.run(gpu, plan)
                except ProgramDeclarationRefused as refusal:
                    if refusal.first_for_its_structure:
                        log.warning(f"Scene Render's frame program was refused: {refusal.reason}")
                    frame_refused = True
                    ctx.report_not_ready(f"Scene Render cannot declare its frame: {refusal.reason}")
                    return False
                except ProgramTextureRefused as refusal:
                    if refusal.owner in (None, THE_FRAME):
                        frame_refused = True
                        ctx.report_not_ready(f"Scene Render cannot draw at {frame_width}x{frame_height}: {refusal.reason}")
                        return False
                    if refusal.owner in drawn_without:
                        # Each refusal leaves one more part out, so the frame is laid out at
                        # most once for each part it wants.
                        raise RuntimeError(
                            f"Scene Render's frame program refused {refusal.name!r} of "
                            f"{refusal.owner}, which this frame already draws without"
                        ) from refusal
                    drawn_without.add(refusal.owner)
                    if refusal.owner == PictureFinish.BLOOM and not bloom.get():
                        # Turned off, a chain the engine cannot hold is not held for later.
                        bloom_held = False
                    the_part_was_refused(refusal.owner, extent, refusal.reason)
                    continue
                break
        if frame_refused:
            frame_refused = False
            if refused is None:
                ctx.report_ready()
        passes_drawn = passes_drawn_of_a_frame(ran, opened_at, frame_program.epoch, frame_program.value_bytes)
        card_images.landed(frame_program.surface_id_read_by)
        shadows.drawn()
        finish.drawn(drawn_with, extent)
        if SceneReflections.PART in drawn_with:
            scene_reflections.drawn()
        if AmbientOcclusion.PART in drawn_with:
            occlusion.drawn()
        if LightWrap.PART in drawn_with:
            wrap.drawn()
        report_the_passes(ctx, passes_drawn)
        frames_recorded.drawn(passes_drawn, passes_began)
        render.write(
            TextureToWrite.of_texture(frame_program.exported(render_ring), SCENE_RENDER_COLOR), timestamp_ns=ctx.time
        )
        scene_linear.write(
            TextureToWrite.of_texture(frame_program.exported(scene_linear_ring), SCENE_LINEAR_COLOR),
            timestamp_ns=ctx.time,
        )
        depth.write(TextureToWrite.of_texture(frame_program.exported(depth_ring), ColorInfo()), timestamp_ns=ctx.time)
        if camera is None:
            return True
        with timed(ctx, "editor view"):
            contents = draw_the_editor_view(ctx, camera)
        if contents is not None:
            report(ctx, contents)
        return True

    return each_frame
