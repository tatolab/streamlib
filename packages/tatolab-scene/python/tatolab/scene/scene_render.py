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
`scene_render_frame_passes` lays them out. Its brightest lights and sky spots cast soft shadows, read from
an atlas `scene_render_shadows` draws ahead of those passes once for each drawing taken up. The light
a dome sends is dimmed where the scene hides the sky, by the ambient occlusion
`scene_render_occlusion` finds after the depth and normals pass, a shiny surface reflects the
rest of the scene in place of the dome where `scene_render_reflections` finds it in the picture,
and surfaces bounce their light onto each other as `scene_render_bounce` gathers it.
A rect or disk light lights from its whole face, through the table `scene_render_area_lights`
holds. The stage camera's picture is anti-aliased between its color pass and its tone map, as `scene_render_finish` draws it.

Each call times itself as the block `whole frame`, and its parts inside it; the graph shows them
under the names in `SCENE_RENDER_TIMED_PARTS`, beside the GPU's time on each pass by its name.
"""

from __future__ import annotations

import time
from typing import Annotated, Any, Callable

from tatolab.sdk import (
    Color,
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
    performance,
)
from tatolab.sdk.color_config import DEFAULT_DISPLAY, DEFAULT_VIEW

from . import _native
from .light import linear_light_of
from .scene_render_area_lights import AreaLightTable
from .scene_render_lights_at_hand import LightsAtHand
from .scene_render_ground_grid import GroundGrid
from .scene_render_haze import HAZE_COLOR_DESCRIPTION, HAZE_DESCRIPTION, Haze
from .scene_render_images import IMAGE_SAMPLERS, IMAGES_BINDING, ImageKernels, drawn_without
from .scene_render_dome_suns import DomeSuns
from .scene_render_environment import EnvironmentKernels, EnvironmentLight
from .scene_render_face_points import FacePoints
from .scene_render_finish import DRAWN_SIZE_DESCRIPTION, PictureFinish
from .scene_render_card_shadows import CardShadows
from .scene_render_copies_shadows import CopiesShadows
from .scene_render_labels import SceneLabels
from .scene_render_left_out import SurfacesDrawnWithout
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
    NEARNESS_BEHIND_THE_GLASS,
    NORMALS,
    NORMALS_FORMAT,
    SHOWN_AS_IT_ARRIVES,
    SHOWN_AS_IT_ARRIVES_FORMAT,
    SHOWN_BEHIND_THE_GLASS,
    SURFACE_MOTION,
    VIDEO_LIGHT,
    VIDEO_LIGHT_FORMAT,
    VIDEO_MASK_FORMAT,
    FinishedLight,
    FramePass,
    PassTargets,
    ProgramTargets,
    create_tone_map_kernel,
    draw_the_passes,
    report_the_wait_on_the_gpu,
    tone_map_pass,
)
from .scene_render_frame_laid_out import (
    THE_FRAME,
    FrameInputs,
    FrameKernels,
    FrameParts,
    editor_view_light_passes,
    lay_out_the_frame,
)
from .scene_render_frame_program import (
    PerFrame,
    ProgramDeclarationRefused,
    ProgramExport,
    ProgramTextureRefused,
    SceneFrameProgram,
)
from .scene_render_opened_stage import OpenedStage
from .scene_render_description import SCENE_RENDER_DESCRIPTION, SCENE_RENDER_REMOVED_INPUTS
from .scene_render_uploaded_drawing import UploadedDrawing
from .scene_render_motion import (
    MOTION_FORMAT,
    SCENE_RENDER_DEPTH_AND_MOTION_FRAGMENT_SLANG,
    SCENE_RENDER_DEPTH_AND_MOTION_VERTEX_SLANG,
    FrameMeasured,
    SURFACE_MOTION_FORMAT, SceneMotion,
    depth_vertex_input,
    length_across,
)
from .scene_render_occlusion import AMBIENT_OCCLUSION_DESCRIPTION, AmbientOcclusion, occlusion_radius
from .scene_render_reflections import REFLECTIONS_DESCRIPTION, SceneReflections
from .scene_render_bounce import BOUNCED_LIGHT_DESCRIPTION, BouncedLight
from .scene_render_material_pictures import MaterialPicture, MaterialPictures, PicturesDownTheWire, materials_pictured
from .scene_render_materialx import MaterialXMaterials
from .scene_render_color_pass_outputs import COLOR_PASS_OUTPUT_FORMATS
from .scene_render_outlines import SceneOutlines
from .scene_render_shading_rates import SHADING_BY_NEED_DESCRIPTION, ShadingRates
from .scene_render_shadows import SHADOW_ATLAS_FORMAT, Shadows
from .scene_render_shadow_tiles import TilesInTurns
from .scene_render_texels_copied_in_on_the_gpu import CopiesSubmittedTogether
from .scene_render_time_samples import CameraTimeSamplesPlayed
from .scene_render_what_a_frame_draws import report_what_the_frame_drew
from .scene_render_timings import report_how_the_frame_was_handed_over, time_the_frame_is_for
from .scene_render_shaders import (
    SCENE_RENDER_COLOR_FRAGMENT_SLANG,
    SCENE_RENDER_PICK_FRAGMENT_SLANG,
    SCENE_RENDER_PUSH_CONSTANT_SIZE,
    SCENE_RENDER_VERTEX_SLANG,
)
from .scene_render_shadow_shaders import SCENE_RENDER_SHADOW_FRAGMENT_SLANG, SCENE_RENDER_SHADOW_VERTEX_SLANG
from .scene_render_card_images import CameraCardImages, CardImages, card_slots_of, cards_not_drawn
from .scene_render_instances import CopiesDrawn, mesh_and_copy_drawn_at
from .scene_render_cameras import CAMERA_DESCRIPTION, DEPTH_IN_FOCUS_DESCRIPTION, FOCUS_DISTANCE_DESCRIPTION, LENS_BLUR_DESCRIPTION, CamerasOfTheScene
from .scene_render_lights_seen import LightsSeen
from .scene_render_picked import PickedInTheView
from .scene_render_particles_numbers import ParticlesOfAFrame, any_fall_in_the_open
from .scene_render_push_constants import push_constants
from .scene_render_traced_light import TracedLight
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

#: The row a Scene Render reports while it draws an editor view: what a gizmo is drawn over it with.
EDITOR_VIEW_ROW_PATH = "/EditorView"
EDITOR_VIEW_ROW_KIND = "EditorView"


@node.meta(
    category="3D",
    description=SCENE_RENDER_DESCRIPTION,
    removed_inputs=SCENE_RENDER_REMOVED_INPUTS,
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
    camera: Input[Annotated[str, Description(CAMERA_DESCRIPTION), Label("Camera")]] = Input(""),
    play_camera_time_samples: Input[
        Annotated[
            bool,
            Description("Play the stage's camera through its transform's time samples, one time code a frame drawn, first to last and again; off, it stands at its default values."),
            Label("Play camera time samples"),
        ]
    ] = Input(False),
    ambient_occlusion: Input[Annotated[bool, FinishOff(False), Description(AMBIENT_OCCLUSION_DESCRIPTION), Label("Ambient occlusion")]] = Input(True),
    ambient_occlusion_shader: Input[
        Annotated[
            str,
            Description(
                "A Slang file of the project that finds the ambient occlusion in place of the "
                "built-in shader, by its path inside the project, as `shaders/occlusion.slang`; "
                "empty for the built-in one."
            ),
            Label("Ambient occlusion shader"),
        ]
    ] = Input(""),
    reflections: Input[Annotated[bool, FinishOff(False), Description(REFLECTIONS_DESCRIPTION), Label("Reflections")]] = Input(True),
    bounced_light: Input[Annotated[bool, FinishOff(False), Description(BOUNCED_LIGHT_DESCRIPTION), Label("Bounced light")]] = Input(True),
    shadows: Input[
        Annotated[
            bool, FinishOff(False),
            Description("Let the lights cast shadows, those of camera cards included; off, every light lights through what stands in its way."),
            Label("Shadows"),
        ]
    ] = Input(True),
    shadow_shader: Input[
        Annotated[
            str,
            Description(
                "A Slang file of the project that reads the lights' shadows in place of the built-in "
                "shader, by its path inside the project, as `shaders/shadow.slang`; empty for the "
                "built-in one."
            ),
            Label("Shadow shader"),
        ]
    ] = Input(""),
    anti_aliasing: Input[
        Annotated[
            bool, FinishOff(False),
            Description("Smooth edges and thin shapes by blending each frame, drawn a fraction of a pixel apart, into the frames before."),
            Label("Anti-aliasing"),
        ]
    ] = Input(True),
    drawn_size: Input[
        Annotated[float, NumberRange(minimum=0.5, maximum=1.0), Description(DRAWN_SIZE_DESCRIPTION), Label("Drawn size")]
    ] = Input(1.0),
    shading_by_need: Input[Annotated[bool, Description(SHADING_BY_NEED_DESCRIPTION), Label("Shading by need")]] = Input(True),
    light_wrap: Input[
        Annotated[
            float, FinishOff(0.0),
            NumberRange(minimum=0.0),
            Description("How strongly the set's light spills onto the edges of a camera card; 0 for none."),
            Label("Light wrap"),
        ]
    ] = Input(0.5),
    haze: Input[Annotated[float, FinishOff(0.0), NumberRange(minimum=0.0), Description(HAZE_DESCRIPTION), Label("Haze")]] = Input(0.0),
    haze_color: Input[Annotated[Color, Description(HAZE_COLOR_DESCRIPTION), Label("Haze color")]] = Input(Color(1.0, 1.0, 1.0)),
    focus_distance: Input[Annotated[float, NumberRange(minimum=0.0), Description(FOCUS_DISTANCE_DESCRIPTION), Label("Focus distance")] | None] = Input(None),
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
    surfaces_drawn_without: Input[SurfacesDrawnWithout] = Input("nothing"),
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
    view_copy: Input[
        Annotated[
            int,
            NumberRange(minimum=0),
            Description(
                "A copy to pick of the object an Instances node adds at `view_prim`, by its "
                "place among them from 0. The report follows it until another pick."
            ),
        ]
        | None
    ] = Input(None),
    view_ground_grid: Input[
        Annotated[
            bool,
            Description("Draw a grid on the ground of the editor view, with the axis lines through the stage's origin, which objects stand on and hide."),
        ]
    ] = Input(False),
    view_outlines: Input[
        Annotated[
            bool,
            Description("Outline each light and camera in the editor view, hidden by the objects in front of it, and pick it by its lines."),
        ]
    ] = Input(False),
    view_through_camera: Input[
        Annotated[str, Description("The path of the scene's camera the view camera stands at, which the editor view does not outline.")] | None
    ] = Input(None),
    view_pixels_per_point: Input[
        Annotated[
            float,
            NumberRange(minimum=0.5, maximum=8.0),
            Description("How many of the editor view's pixels one point of the screen it is shown on is, which its lines are as wide by."),
        ]
    ] = Input(1.0),
    cards: PinGroup[CameraCardImages],
    material_pictures: PinGroup[MaterialPicture],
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
    video_mask: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(VIDEO_MASK_FORMAT),
            Description(
                "How much of each pixel of `scene_linear` is a camera card's or background's "
                "video: 1 where only video shows, 0 on the set, in between on soft edges. Link it "
                "to a node that treats the set's light alone, as a glow that leaves the presenter "
                "as they are"
            ),
            Label("Video mask"),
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
    motion: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(MOTION_FORMAT),
            Description(
                "How far each pixel moved since the last frame, in pixels, red to the right and green "
                "down, as an Optical flow node hands it on: what moved in the scene and the camera's "
                "own motion, 0 right after a cut. Link it to a node that blurs or follows what moves"
            ),
            Label("Motion"),
        ]
    ],
    depth_in_focus: OutputPin[Annotated[float, Description(DEPTH_IN_FOCUS_DESCRIPTION), Label("Depth in focus")]],
    lens_blur: OutputPin[Annotated[float, Description(LENS_BLUR_DESCRIPTION), Label("Lens blur")]],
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
    driven attributes on the open stage, and draws it every frame into `render`, `depth` and `motion`.

    Until a state arrives the node reports itself not ready and draws nothing. While the one
    that arrived cannot be opened or followed, it reports itself not ready, saying why, and
    draws on the last stage it could follow, if it had one. A frame whose program the engine
    refuses to declare draws nothing and reports the node not ready, saying why, warning once
    for each such frame's layout, which is declared again only after
    `DECLARATION_RETRIED_AFTER_FRAMES` frames of it.

    Each picture is drawn into a 16-bit float target and tone mapped into the 8-bit sRGB one
    handed on, by `exposure` and the Khronos PBR Neutral curve, so light brighter than white rolls
    off instead of clipping; a camera card's video is shown as it arrives. The stage camera's
    picture is anti-aliased over the frames before the tone map, as `scene_render_finish` draws it;
    a GPU that refuses its pictures draws without it, warning once for the size. Light brighter
    than white glows through a Bloom node reading `scene_linear`.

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
        "depth_test": "greater",
        "cull_mode": "none",
        "samplers": IMAGE_SAMPLERS,
    }
    color_kernel = ctx.gpu_full_access.create_graphics_kernel(
        color_attachment_formats=COLOR_PASS_OUTPUT_FORMATS,
        color_blend=COLOR_BLEND,
        fragment_source=SCENE_RENDER_COLOR_FRAGMENT_SLANG,
        label="scene-render-color",
        **kernel_arguments,
    )
    depth_kernel = ctx.gpu_full_access.create_graphics_kernel(
        color_attachment_formats=[DEPTH_TEXTURE_FORMAT, NORMALS_FORMAT, SURFACE_MOTION_FORMAT],
        fragment_source=SCENE_RENDER_DEPTH_AND_MOTION_FRAGMENT_SLANG,
        label="scene-render-depth",
        **{
            **kernel_arguments,
            "vertex_source": SCENE_RENDER_DEPTH_AND_MOTION_VERTEX_SLANG,
            "vertex_input": depth_vertex_input(VERTEX_INPUT),
        },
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
    behind_the_glass = {
        BEHIND_THE_GLASS: light_targets[HDR_COLOR],
        SHOWN_BEHIND_THE_GLASS: light_targets[SHOWN_AS_IT_ARRIVES],
    }
    editor_targets = PassTargets({**light_targets, **behind_the_glass})
    # The stage camera's picture adds the depth and normals pass's targets, its nearness copied out
    # as `depth`: held by its frame program at the picture's size, ahead of every part's.
    frame_targets = ProgramTargets(
        {
            DEPTH_ATTACHMENT: light_targets[DEPTH_ATTACHMENT],
            NEARNESS: (DEPTH_TEXTURE_FORMAT, DEPTH_DRAWN_USAGE),
            NORMALS: (NORMALS_FORMAT, DRAWN_AND_READ_USAGE),
            SURFACE_MOTION: (SURFACE_MOTION_FORMAT, DRAWN_AND_READ_USAGE),
            HDR_COLOR: light_targets[HDR_COLOR],
            SHOWN_AS_IT_ARRIVES: light_targets[SHOWN_AS_IT_ARRIVES],
            VIDEO_LIGHT: light_targets[VIDEO_LIGHT],
            CARD_LIGHT: (CARD_LIGHT_FORMAT, DRAWN_AND_READ_USAGE),
            **behind_the_glass,
            NEARNESS_BEHIND_THE_GLASS: (DEPTH_TEXTURE_FORMAT, DEPTH_DRAWN_USAGE),
        },
        of_the_picture=(CARD_LIGHT,),
    )
    tone_map_kernel = create_tone_map_kernel(ctx.gpu_full_access, RENDER_TEXTURE_FORMAT)
    dome_suns, copies_together = DomeSuns(), CopiesSubmittedTogether()
    casts_shadows = {
        **kernel_arguments, "depth_test": "less",
        "color_attachment_formats": [SHADOW_ATLAS_FORMAT],
        "vertex_source": SCENE_RENDER_SHADOW_VERTEX_SLANG,
        "fragment_source": SCENE_RENDER_SHADOW_FRAGMENT_SLANG,
    }
    scene_shadows = Shadows(
        ctx.gpu_full_access.create_graphics_kernel(**casts_shadows, label="scene-render-shadows"),
        dome_suns, TilesInTurns(ctx.gpu_full_access, casts_shadows), copies_together,
    )
    card_shadows = CardShadows(ctx.gpu_full_access, kernel_arguments)
    materialx = MaterialXMaterials(ctx.gpu_full_access, ctx.project_directory, kernel_arguments)
    area_light_table, lights_at_hand = AreaLightTable(ctx.gpu_full_access), LightsAtHand()
    scene_motion, occlusion = SceneMotion(ctx.gpu_full_access), AmbientOcclusion(ctx.gpu_full_access, ctx.project_directory)
    scene_reflections, bounced = SceneReflections(ctx.gpu_full_access), BouncedLight(ctx.gpu_full_access, copies_together)
    finish = PictureFinish(ctx.gpu_full_access)
    wrap = LightWrap(ctx.gpu_full_access)
    environment_light = EnvironmentLight(EnvironmentKernels(ctx.gpu_full_access), dome_suns)
    scene_linear_kernel = create_tone_map_kernel(ctx.gpu_full_access, SCENE_LINEAR_FORMAT, scene_linear=True)
    copies_shadows = CopiesShadows(ctx.gpu_full_access, kernel_arguments)
    cards_through_the_view = CardsThroughTheView(ctx.project_directory)
    render_ring = NodeOutputTextureRing(RENDER_TEXTURE_FORMAT, DRAWN_AND_SAMPLED_USAGE)
    scene_linear_ring = NodeOutputTextureRing(SCENE_LINEAR_FORMAT, DRAWN_AND_SAMPLED_USAGE)
    video_mask_ring = NodeOutputTextureRing(VIDEO_MASK_FORMAT, DRAWN_AND_SAMPLED_USAGE)
    depth_ring = NodeOutputTextureRing(DEPTH_TEXTURE_FORMAT, DEPTH_HANDED_ON_USAGE)
    editor_ring = NodeOutputTextureRing(RENDER_TEXTURE_FORMAT, DRAWN_AND_SAMPLED_USAGE)
    pick_target: Any = None
    # The editor view's size the GPU last refused a depth target at, which the node warned about.
    editor_size_refused: "tuple[int, int] | None" = None
    picked, lights_seen, scene_cameras = PickedInTheView(), LightsSeen(), CamerasOfTheScene()
    # The contents last reported: the `EditorView` row, or `None` for none.
    reported: "list[dict[str, Any]] | None" = None
    traced_light = TracedLight(ctx.gpu_full_access, ctx.gpu_limited_access)
    uploaded = UploadedDrawing(ImageKernels(ctx.gpu_full_access), traced_light.vertex_usage, copies_together)
    opened: "OpenedStage | None" = None
    drawing_textures: Any = None
    # What every draw of the drawing takes: its bindings, and its vertex and index buffers.
    drawn_from: "dict[str, Any]" = {}
    card_images = CardImages()
    pictures, pictures_down_the_wire = MaterialPictures(), PicturesDownTheWire()
    instanced_copies, labels = CopiesDrawn(), SceneLabels(ctx.gpu_full_access)
    ground_grid, outlines = GroundGrid(ctx.gpu_full_access), SceneOutlines(ctx.gpu_full_access)
    # The stage camera's frame, declared once as a frame program and run each frame from what
    # that frame changes, which exports its pictures through the rings.
    frame_program = SceneFrameProgram("scene render")
    frame_kernels = FrameKernels(color_kernel, depth_kernel, tone_map_kernel, scene_linear_kernel)
    frame_parts = FrameParts(
        scene_shadows, copies_shadows, card_shadows, area_light_table, scene_motion, occlusion, scene_reflections, bounced, traced_light, finish, wrap, ShadingRates(ctx.gpu_limited_access, traced_light.shadows.served), Haze(ctx.gpu_full_access), materialx, instanced_copies, labels, cards_through_the_view,
        environment_light, frame_targets, ProgramExport(render_ring), ProgramExport(scene_linear_ring),
        ProgramExport(video_mask_ring), ProgramExport(depth_ring),
    )
    # What every draw of this frame takes, and which image slot each card draws from.
    drawn_this_frame: "dict[str, Any]" = {}
    # What the passes drawing the surfaces bind beside them: the light of the scene's lights.
    lit_by: "dict[str, Any]" = {}
    card_slots: "tuple[int, int]" = (0, 0)
    held_face_points = FacePoints()
    played_camera = CameraTimeSamplesPlayed()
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
    warned_missing: "set[str]" = set()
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
            pictured, textures = materials_pictured(material_pictures.get(), state, following.prims_of_the_materials), None
            if changed_values is not None and pictured == following.pictured:
                textures = following.stage.drawing_textures_with_moved_prims(drawing_textures, changed_values)
            if textures is None:
                textures, changed_values = following.stage.drawing_textures(pictured), None
                scene_shadows.in_turns.forget_what_is_drawn()
            framed = following.framed if following.framed is not None else textures.bounds
            try:
                environment_light.hold_what_every_scene_reads(ctx.gpu_limited_access)
                uploaded_drawing = uploaded.upload(ctx.gpu_limited_access, textures)
                # Its views are written only once their texture is in hand, so a refusal leaves
                # the last drawing's in place.
                # No shadow follows a camera a node adds, so those drawn are kept.
                shadows_stand = following.moves_cameras_alone(changed_values) and not scene_shadows.must_be_taken_up_again
                shadowed_by = lit_by if shadows_stand else card_shadows.take_up(ctx.gpu_limited_access, textures, scene_shadows)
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
                uploaded.must_be_uploaded_again = True
                raise
        except BaseException:
            # The state followed is given back, so the next frame takes the new one up again.
            if kept is not None:
                following.follow(kept)
            raise
        # Everything is in hand: the stage, its drawing and what it is drawn from change together.
        if following is not opened:
            picked.forget_the_copy()
        if changed_values is not None:
            materialx.placed_again(drawing_textures, textures)
        opened, drawing_textures, drawn_from = following, textures, uploaded_drawing
        lit_by = {**shadowed_by, **environment_light.bindings(ctx.gpu_limited_access, textures), **area_lit_by, **lights_at_hand.binding(textures)}
        card_shadows.taken_up(scene_shadows)
        opened.framed, opened.pictured = framed, pictured
        for missing in drawn_without(textures):
            if missing not in warned_missing:
                warned_missing.add(missing)
                log.warning(f"Scene Render draws without {missing}")

    def mesh_drawn_at(
        gpu: Any,
        view_size: "tuple[int, int]",
        view: Any,
        constants: bytes,
        pick: Vector3,
        draw_arguments: "dict[str, Any]",
    ) -> "tuple[str | None, int | None]":
        """The path of the mesh the pick pass draws at `pick`'s pixel of the editor view, drawn
        with `draw_arguments` as the color pass draws it there, and which copy of an instanced
        object it is, from 0; `None` for each where none is, and the path alone of the light or
        camera whose outline is drawn there instead. Raises `RuntimeError` when the GPU
        refuses the pick target."""
        nonlocal pick_target
        if pick_target is None or (pick_target.width, pick_target.height) != view_size:
            target = gpu.acquire_texture(*view_size, PICK_TEXTURE_FORMAT, DEPTH_DRAWN_USAGE, stays_in_the_node=True)
            if pick_target is not None:
                pick_target.close()
            pick_target = target
        draw_the_passes(
            gpu,
            [
                *instanced_copies.with_the_copies(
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
                *outlines.pick_passes(view, view_size, view_pixels_per_point.get(), pick_target, editor_targets[DEPTH_ATTACHMENT]),
            ],
        )
        index, copy = mesh_and_copy_drawn_at(pick_target, pick)
        if index < 0:
            return (None if index == -1 else outlines.path_numbered(-1 - index)), None
        return drawing_textures.path_of_mesh(index), copy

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

    def draw_the_editor_view(ctx: RuntimeContextLimitedAccess, seen_from: Transform) -> "list[dict[str, Any]] | None":
        """Draw `editor_view` from `seen_from` and take up a new pick, handing back the
        contents to report; `None` where the GPU refuses the view's depth target."""
        nonlocal editor_size_refused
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
            *view_size, list(seen_from.numbers), view_field_of_view.get(), instanced_copies.box
        )
        constants, laid_over_constants = (
            push_constants(drawing_textures, view, card_slots, held_face_points.count, part) for part in (False, True)
        )
        draw_arguments = {
            **drawn_this_frame,
            # A pass list binds the points themselves, which the frame program imports.
            "bindings": {**drawn_this_frame["bindings"], "face_points": held_face_points.binding_in_a_pass_list(gpu)},
            "index_buffer": uploaded.index_buffer_for("editor indices", drawing_textures, view),
        }
        lights = lights_seen.reported(drawing_textures, placement_of)
        cameras = scene_cameras.reported(
            drawing_textures, (width.get(), height.get()), scene_cameras.looked_through(drawing_textures, camera.get()), placement_of
        )
        if view_outlines.get():
            outlines.take_up(gpu, lights, cameras, view_prim.get(), view_through_camera.get())
        else:
            outlines.clear()
        pixels_per_point = view_pixels_per_point.get()
        target = editor_ring.next_texture_for_this_frame(gpu, *view_size)
        draw_the_passes(
            gpu,
            [
                *editor_view_light_passes(
                    gpu, frame_kernels.color, frame_parts, editor_targets, view_size, view, drawing_textures,
                    (constants, laid_over_constants), draw_arguments, lit_by,
                    uploaded.in_view(gpu, "editor indices", materialx.meshes, view),
                ),
                tone_map_pass(
                    tone_map_kernel,
                    target,
                    view_size,
                    exposure.get(),
                    (FinishedLight.drawn_into(editor_targets), editor_targets[HDR_COLOR], 0.0),
                    environment_light.backdrop(gpu, view),
                ),
                *(
                    ground_grid.passes(view, view_size, drawing_textures.z_up, pixels_per_point, target, editor_targets[DEPTH_ATTACHMENT])
                    if view_ground_grid.get() else []
                ),
                *outlines.passes(view, view_size, pixels_per_point, target, editor_targets[DEPTH_ATTACHMENT]),
                *labels.editor_view_passes(gpu, view, view_size, target, editor_targets[DEPTH_ATTACHMENT]),
            ],
        )
        editor_view.write(TextureToWrite.of_texture(target, SCENE_RENDER_COLOR), timestamp_ns=time_the_frame_is_for(ctx))
        nodes = opened.prims_of_the_nodes if opened is not None else []
        try:
            picked.take_up(
                pick_at.get(), (view_prim.get(), view_copy.get()), instanced_copies, nodes,
                lambda point: mesh_drawn_at(gpu, view_size, view, constants, point, draw_arguments),
            )
        except RuntimeError as refusal:
            log.warning(f"Scene Render cannot pick in its editor view: {refusal}")
        properties: "dict[str, Any]" = {
            "view": view_matrix,
            "projection": projection_matrix,
            "width": view_size[0],
            "height": view_size[1],
            "nodes": nodes,
            "lights": lights,
            "cameras": cameras,
        }
        picked_now = picked.reported(instanced_copies, placement_of)
        if picked_now is not None:
            properties["picked"] = picked_now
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
        """Copy in the cards' newest images, the materials' newest pictures and the newest face
        points, and bind them for this frame's draws."""
        nonlocal drawn_this_frame, card_slots
        gpu = ctx.gpu_limited_access
        elements = list(cards.get())
        card_paths = list(drawing_textures.card_paths)
        shown = list(material_pictures.get())
        if newest is not None and opened is not None:
            shown += pictures_down_the_wire.elements(newest, opened.prims_of_the_materials)
        landed = [*card_images.land(gpu, elements, () if newest is None else newest.copies, time_the_frame_is_for(ctx)), *pictures.land(gpu, shown)]
        for warning in [*landed, *cards_not_drawn(card_paths, elements)]:
            if warning not in warned_cards:
                warned_cards.add(warning)
                log.warning(warning)
        card_slots = card_slots_of(card_paths, elements, card_images.has_video)
        held_face_points.take_up(face_points.read())
        images, materialx.pictures = pictures.bound_after(drawn_from["bindings"][IMAGES_BINDING])
        drawn_this_frame = {
            **drawn_from,
            "bindings": {
                **drawn_from["bindings"],
                IMAGES_BINDING: images,
                **card_images.bindings(gpu),
                "face_points": held_face_points.binding(gpu),
            },
        }

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        with performance.timed_block("whole frame"):
            try:
                published = draw_one_frame(ctx)
            except BaseException as failure:
                # A frame dropped for want of room is no `Exception`: its cards' frames are sound.
                card_images.undo_this_landing(name_again=not isinstance(failure, Exception))
                pictures.undo_this_landing(name_again=not isinstance(failure, Exception))
                raise
            if not published:
                # A frame that drew nothing ran none of the copies its landing planned.
                card_images.undo_this_landing()
                pictures.undo_this_landing()
                return
            played_camera.the_frame_was_published()

    def draw_one_frame(ctx: RuntimeContextLimitedAccess) -> bool:
        """Draw this frame, reporting the time each part of it takes; whether it was published."""
        nonlocal newest, opened, refused, drawn, frame_refused
        seen_from = view_camera.get()
        if seen_from is None:
            # Let go of the editor view first, whatever keeps this frame from drawing.
            picked.forget()
            report(ctx, None)
        arrived = scene.read()
        if isinstance(arrived, SceneState):
            newest = arrived
        if newest is None:
            ctx.report_not_ready("Scene Render has no scene to draw. To fix: link a Scene node's `stage` to its `scene`")
            return False
        scene_shadows.casting = shadows.get()
        if newest == refused and opened is not None and scene_shadows.must_be_taken_up_again:
            try:
                take_up(ctx, opened.state)  # The scene still drawn while the newest is refused.
            except (ValueError, LookupError, RuntimeError):
                scene_shadows.left_as_taken_up()
        if newest != refused and (
            opened is None or newest != opened.state or uploaded.must_be_uploaded_again or scene_shadows.must_be_taken_up_again
            or materials_pictured(material_pictures.get(), newest, opened.prims_of_the_materials) != opened.pictured
        ):
            try:
                with performance.timed_block("take_up"):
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
        frame_width, frame_height = picture_extent = (width.get(), height.get())
        extent = finish.extent_drawn(picture_extent, drawn_size.get() if anti_aliasing.get() else 1.0)
        gpu = ctx.gpu_limited_access
        occlusion.own_shader.take_up(gpu, ambient_occlusion_shader.get())
        materialx.matte.take_up(gpu, shadow_shader.get(), materialx.own_shadows)
        materialx.surfaces.values_built_in.left_out = surfaces_drawn_without.get()
        wanted = {THE_FRAME}
        wanted |= {AmbientOcclusion.PART} if ambient_occlusion.get() else set()
        wanted |= {SceneReflections.PART} if reflections.get() else set()
        wanted |= {BouncedLight.PART} if bounced_light.get() else set()
        wanted |= {PictureFinish.ANTI_ALIASING, *([ShadingRates.PART] if shading_by_need.get() else [])} if anti_aliasing.get() else set()
        wanted |= {LightWrap.PART} if light_wrap.get() > 0 else set()
        wanted |= {Haze.PART} if haze.get() > 0 else set()
        if not anti_aliasing.get():
            finish.turned_off_anti_aliasing()
        with performance.timed_block("cards"):
            take_up_the_cards(ctx)
        with performance.timed_block("view and index buffer"):
            # The copies cast their shadows where they are now.
            scene_shadows.copies_stale |= instanced_copies.take_up(gpu, drawing_textures, opened.state.added, card_images.copies_drawn)
            labels.take_up(drawing_textures, opened.state.added, card_images.copies_drawn)
            copies_shadows.take_up(gpu, instanced_copies, scene_shadows)
            # A project's own shadows are read from the atlas, for every light.
            shadows_traced = materialx.matte.own_shader.kernel is None
            wanted |= traced_light.follow(gpu, drawing_textures, drawn_from["vertex_buffers"][0], instanced_copies, shadows.get(), shadows_traced, bounced_light.get(), reflections.get(), any_fall_in_the_open(newest.particles, drawing_textures.z_up))
            # Every draw of the scene reads its instance's row after its corners.
            drawn_this_frame["vertex_buffers"] = [*drawn_from["vertex_buffers"], instanced_copies.instances_buffer]
            through = scene_cameras.looked_through(drawing_textures, camera.get())
            camera_world = played_camera.camera_world_for_this_frame(play_camera_time_samples.get(), opened.stage, through)
            view = drawing_textures.view(frame_width, frame_height, opened.framed, camera_world, through, instanced_copies.box)
            constants = PerFrame(push_constants(drawing_textures, view, card_slots, held_face_points.count, drawn_share=finish.drawn_share))
            draw_arguments = {**drawn_this_frame, "index_buffer": uploaded.index_buffer_for("indices", drawing_textures, view)}
            materialx.meshes.take_up(drawing_textures)
            materialx.meshes.picture_height = frame_height
            scene_shadows.draw_in_turns(gpu, drawing_textures, materialx.meshes, traced_light.finds_every_shadow)
            in_view = uploaded.in_view(gpu, "indices", materialx.meshes, view)
            scene_motion.take_up(
                FrameMeasured(view, extent, (opened.state.source, through), played_camera.time_code),
                length_across(opened.framed),
            )
            frame_before = scene_motion.bindings(*uploaded.records_before(gpu), materialx.numbers_of(drawing_textures, pictures.materials_shown_anew()))
        frame_inputs = FrameInputs(
            extent, picture_extent, view, drawing_textures, draw_arguments, frame_before, constants, card_slots, held_face_points.count, lit_by,
            card_images.landing().beside(pictures.landing()), exposure.get(), light_wrap.get(), shown_on_display.get(), shown_through_view.get(), occlusion_radius(opened.framed),
            reflections.get() or bounced_light.get(), held_face_points.frames_imported(), in_view, pictures.glowing(lambda path: materialx.numbers_of(drawing_textures, {path})),
            (haze.get(), linear_light_of(haze_color.get())), ParticlesOfAFrame(newest.particles, time_the_frame_is_for(ctx), drawing_textures.z_up),
        )
        passes_began = time.perf_counter()
        # The passes in the order they draw, one frame of the program, submitted once: the shadows
        # first, only in the frame after a change was taken up. The color pass clears the depth
        # attachment, since a surface partly see-through drew there and hides nothing behind it. A
        # part whose textures the engine cannot hold is drawn without, and a frame whose program's
        # declaration is refused draws nothing, each warned about once.
        drawn_without: "set[str]" = set()
        with performance.timed_block("frame passes"):
            while True:
                plan, drawn_with = lay_out_the_frame(gpu, frame_kernels, frame_parts, wanted - drawn_without, frame_inputs)
                copies_together.submit(gpu)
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
                    frame_parts.refused(refusal.owner, extent, refusal.reason)
                    if finish.drawn_share < 1.0 and refusal.owner == PictureFinish.ANTI_ALIASING:
                        return False  # The next frame is drawn at the picture's size.
                    continue
                break
        if frame_refused:
            frame_refused = False
            if refused is None:
                ctx.report_ready()
        card_images.landed(frame_program.surface_id_read_by)
        pictures.landed(frame_program.surface_id_read_by)
        frame_parts.drawn(drawn_with, extent)
        uploaded.drawn()
        report_the_wait_on_the_gpu(ctx, ran)
        report_what_the_frame_drew(
            plan, drawing_textures.lights, [uploaded.ranges_in_view("indices"), materialx.in_the_picture.ranges_in_view, scene_shadows.in_turns],
        )
        report_how_the_frame_was_handed_over(
            ran,
            (opened_at - passes_began) * 1000.0,
            declarations=frame_program.epoch,
            value_bytes=frame_program.value_bytes,
            face_point_count=held_face_points.count,
            time_code=played_camera.time_code,
        )
        render.write(TextureToWrite.of_texture(frame_program.exported(render_ring), SCENE_RENDER_COLOR), timestamp_ns=time_the_frame_is_for(ctx))
        scene_linear.write(
            TextureToWrite.of_texture(frame_program.exported(scene_linear_ring), SCENE_LINEAR_COLOR), timestamp_ns=time_the_frame_is_for(ctx)
        )
        video_mask.write(
            TextureToWrite.of_texture(frame_program.exported(video_mask_ring), ColorInfo()), timestamp_ns=time_the_frame_is_for(ctx)
        )
        depth.write(TextureToWrite.of_texture(frame_program.exported(depth_ring), ColorInfo()), timestamp_ns=time_the_frame_is_for(ctx))
        motion.write(TextureToWrite.of_texture(frame_program.exported(scene_motion.ring), ColorInfo()), timestamp_ns=time_the_frame_is_for(ctx))
        in_focus, blur = scene_cameras.focus(drawing_textures, picture_extent, through, view, focus_distance.get())
        depth_in_focus.write(in_focus)
        lens_blur.write(blur)
        if seen_from is None:
            return True
        with performance.timed_block("editor view"):
            contents = draw_the_editor_view(ctx, seen_from)
        if contents is not None:
            report(ctx, contents)
        return True

    return each_frame
