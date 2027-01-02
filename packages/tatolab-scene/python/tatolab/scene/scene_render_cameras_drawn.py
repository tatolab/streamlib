# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The cameras one Scene Render draws its scene through, each into pictures of its own size.

Each camera's frame is a frame program of its own, whose passes read the one scene the node holds: its
meshes, textures, materials and shadows. What goes on from one frame of a camera to the next, as its
anti-aliasing and its motion do, is the camera's own. The first camera's program runs ahead of the
others and draws what every one of them reads, such as the shadows, once a frame.
"""

from __future__ import annotations

import time
from collections.abc import Sequence
from dataclasses import dataclass, replace
from typing import Annotated, Any

from tatolab.sdk import (
    ColorInfo,
    Description,
    Label,
    NodeOutputTextureRing,
    NumberRange,
    OutputPin,
    Texture,
    TexturePixelFormats,
    TextureToWrite,
    log,
)

from .scene_render_bounce import BouncedLight
from .scene_render_cameras import CAMERA_DESCRIPTION, CamerasOfTheScene
from .scene_render_depth_shown import DepthShown
from .scene_render_finish import PictureFinish
from .scene_render_frame_laid_out import (
    THE_FRAME,
    FrameInputs,
    FrameKernels,
    FrameParts,
    SceneOfAFrame,
    ValuesAWireChanges,
    lay_out_the_frame,
)
from .scene_render_frame_passes import VIDEO_MASK_FORMAT
from .scene_render_frame_program import (
    FramePlan,
    PerFrame,
    ProgramDeclarationRefused,
    ProgramExport,
    ProgramTextureRefused,
    SceneFrameProgram,
)
from .scene_render_haze import Haze
from .scene_render_light_wrap import LightWrap
from .scene_render_motion import MOTION_FORMAT, FrameMeasured, SceneMotion, length_across
from .scene_render_occlusion import AmbientOcclusion
from .scene_render_particles import ParticlesDrawn
from .scene_render_push_constants import push_constants
from .scene_render_reflections import SceneReflections
from .scene_render_targets import (
    DEPTH_TEXTURE_FORMAT,
    RENDER_TEXTURE_FORMAT,
    SCENE_LINEAR_COLOR,
    SCENE_LINEAR_FORMAT,
    SCENE_RENDER_COLOR,
)
from .scene_render_shading_rates import ShadingRates
from .scene_render_time_samples import CameraTimeSamplesPlayed
from .scene_render_traced_light import TracedLight
from .scene_render_uploaded_drawing import INDICES, UploadedDrawing


@dataclass(frozen=True)
class PicturedCamera:
    """A camera of the scene a Scene Render draws, the size of its pictures and where they go: one
    element of `more_cameras`, or the node's own."""

    render: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(RENDER_TEXTURE_FORMAT),
            Description("The scene drawn from this camera, over transparent black"),
            Label("Render"),
        ]
    ]
    scene_linear: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(SCENE_LINEAR_FORMAT),
            Description("This camera's picture before it is tone mapped, as the node's own `scene_linear`"),
            Label("Scene linear"),
        ]
    ]
    video_mask: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(VIDEO_MASK_FORMAT),
            Description("How much of each pixel of this camera's `scene_linear` is a card's or background's video"),
            Label("Video mask"),
        ]
    ]
    depth: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(DEPTH_TEXTURE_FORMAT),
            Description("How near each pixel of this camera's picture is, as the node's own `depth`"),
            Label("Depth"),
        ]
    ]
    depth_shown: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(DEPTH_TEXTURE_FORMAT),
            Description("How near what each pixel of this camera's picture shows is, as the node's own `depth_shown`"),
            Label("Depth shown"),
        ]
    ]
    motion: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(MOTION_FORMAT),
            Description("How far each pixel of this camera's picture moved since the last frame, as the node's own `motion`"),
            Label("Motion"),
        ]
    ]
    depth_in_focus: OutputPin[
        Annotated[float, Description("What this camera's `depth_shown` and `depth` hold at its focus distance"), Label("Depth in focus")]
    ]
    lens_blur: OutputPin[
        Annotated[
            float,
            Description("How large a disc this camera's lens blurs a point over, as the node's own `lens_blur`"),
            Label("Lens blur"),
        ]
    ]
    camera: Annotated[str, Description(CAMERA_DESCRIPTION), Label("Camera")] = ""
    width: Annotated[int, NumberRange(minimum=1), Description("This camera's picture's width in pixels.")] = 1280
    height: Annotated[int, NumberRange(minimum=1), Description("This camera's picture's height in pixels.")] = 720


class KernelsMadeOnce:
    """The kernels `gpu` makes, each made or refused the first time it is asked for, so what draws
    one more camera draws through those of the first: no kernel is made during a frame."""

    def __init__(self, gpu: Any) -> None:
        self._gpu = gpu
        self._made: "dict[str, Any]" = {}

    def create_graphics_kernel(self, **arguments: Any) -> Any:
        return self._once(self._gpu.create_graphics_kernel, "graphics", arguments)

    def create_compute_kernel(self, **arguments: Any) -> Any:
        return self._once(self._gpu.create_compute_kernel, "compute", arguments)

    def _once(self, make: Any, kind: str, arguments: "dict[str, Any]") -> Any:
        known_by = repr((kind, sorted(arguments.items())))
        if known_by not in self._made:
            try:
                self._made[known_by] = make(**arguments)
            except RuntimeError as refusal:
                self._made[known_by] = refusal
        made = self._made[known_by]
        if isinstance(made, RuntimeError):
            raise made
        return made


class CameraNotDrawn(Exception):
    """The engine refused a camera's frame, for the reason it says; nothing of it ran."""


@dataclass(frozen=True, kw_only=True)
class SceneSeen:
    """The scene a frame's cameras look at, and how each one's pictures are drawn."""

    #: The `OpenedStage` drawn, its drawing as uploaded, and the cameras it holds.
    opened: Any
    uploaded: UploadedDrawing
    cameras: CamerasOfTheScene
    #: What the frame draws of it, whichever camera it is seen through.
    scene: SceneOfAFrame
    #: The records the frame before read, and whether they hold others than this one's.
    records_before: "tuple[Any, bool]"
    #: The index of each material a live picture of which changed this frame.
    materials_shown_anew: "Sequence[int]"
    #: The parts of a frame asked for, and the share of its picture's size each way a scene is drawn at.
    wanted: "set[str]"
    drawn_share: float
    plays_time_samples: bool


@dataclass(frozen=True)
class CameraFrame:
    """A camera's frame that ran: its plan, the frame as the program answered it, and how long
    laying it out took."""

    plan: FramePlan
    ran: Any
    laid_out_ms: float


class CameraDrawn:
    """What draws one camera's frames, and what goes on from one of them to the next."""

    def __init__(self, parts: FrameParts, kernels: FrameKernels, apart: str = "") -> None:
        """`apart` tells what this camera holds from what the node's others do, by its name."""
        self.parts, self._kernels, self.apart = parts, kernels, apart
        self.program = SceneFrameProgram(f"scene render{apart}", apart)
        #: The index buffer it draws the scene through, its see-through meshes farthest from it first.
        self.indices = f"{INDICES}{apart}"
        self.played = CameraTimeSamplesPlayed()
        self._frames_missed = 0
        # The nearness in focus this frame and how far its lens blurs, as `CamerasOfTheScene.focus` finds them.
        self._focus = (0.0, 0.0)
        self._warned_of: "str | None" = None

    def size_drawn(self, pictured: PicturedCamera, share: float) -> "tuple[tuple[int, int], tuple[int, int]]":
        """The size its scene is drawn at this frame, and that of its pictures."""
        picture = (pictured.width, pictured.height)
        return self.parts.finish.extent_drawn(picture, share), picture

    def look(
        self, gpu: Any, seen: SceneSeen, pictured: PicturedCamera, focus_distance: "float | None", first: bool
    ) -> FrameInputs:
        """What this frame of the camera `pictured` names is laid out from, `focus_distance` standing in
        for the camera's own; `first`, it draws what every camera reads."""
        parts, scene, opened = self.parts, seen.scene, seen.opened
        textures, finish, meshes = scene.textures, parts.finish, parts.materialx.meshes
        extent, picture = self.size_drawn(pictured, seen.drawn_share)
        through = seen.cameras.looked_through(textures, pictured.camera)
        camera_world = self.played.camera_world_for_this_frame(seen.plays_time_samples, opened.stage, through)
        view = textures.view(*picture, opened.framed, camera_world, through, parts.copies.box)
        self._focus = seen.cameras.focus(textures, picture, through, view, focus_distance)
        constants = PerFrame(
            push_constants(textures, view, scene.card_slots, scene.face_point_count, drawn_share=finish.drawn_share)
        )
        if not first:
            try:
                seen.uploaded.hold_another_index_buffer(gpu, self.indices, textures)
            except RuntimeError as refusal:
                raise CameraNotDrawn(f"hold its index buffer: {refusal}") from refusal
        indices = seen.uploaded.index_buffer_for(self.indices, textures, view)
        meshes.picture_height = picture[1]
        in_view = seen.uploaded.in_view(gpu, self.indices, meshes, view)
        parts.motion.take_up(
            FrameMeasured(view, extent, (opened.state.source, through, self._frames_missed), self.played.time_code),
            length_across(opened.framed),
        )
        return FrameInputs(
            **{
                **vars(scene),
                "draw_arguments": {**scene.draw_arguments, "index_buffer": indices},
                "extent": extent,
                "picture_extent": picture,
                "view": view,
                "frame_before": parts.motion.bindings(*seen.records_before, seen.materials_shown_anew),
                "constants": constants,
                "in_view": in_view,
                "draws_what_every_camera_reads": first,
            }
        )

    def draw(self, gpu: Any, frame: FrameInputs, wanted: "set[str]", copies_together: Any) -> "CameraFrame | None":
        """Run `frame` with the parts `wanted`, after what was added to `copies_together`; `None` where
        only the next one can be drawn. Raises `CameraNotDrawn` where the engine refuses it.

        The passes are one frame of the camera's program, submitted once, in the order they draw: the
        shadows first, only in the frame after a change was taken up. The color pass clears the depth
        attachment, since a surface partly see-through drew there and hides nothing behind it. A part
        whose textures the engine cannot hold is drawn without, warned about once."""
        began = time.perf_counter()
        _, blur = self._focus
        wanted = wanted | {DepthShown.PART} if blur > 0 else wanted
        drawn_without: "set[str]" = set()
        while True:
            plan, drawn_with = lay_out_the_frame(gpu, self._kernels, self.parts, wanted - drawn_without, frame)
            copies_together.submit(gpu)
            laid_out_ms = (time.perf_counter() - began) * 1000.0
            try:
                ran = self.program.run(gpu, plan)
            except ProgramDeclarationRefused as refusal:
                if refusal.first_for_its_structure:
                    log.warning(f"Scene Render's frame program was refused{self.apart}: {refusal.reason}")
                raise CameraNotDrawn(f"declare its frame: {refusal.reason}") from refusal
            except ProgramTextureRefused as refusal:
                if refusal.owner in (None, THE_FRAME):
                    width, height = frame.picture_extent
                    raise CameraNotDrawn(f"draw at {width}x{height}: {refusal.reason}") from refusal
                if refusal.owner in drawn_without:
                    # Each refusal leaves one more part out, so the frame is laid out at
                    # most once for each part it wants.
                    raise RuntimeError(
                        f"Scene Render's frame program refused {refusal.name!r} of "
                        f"{refusal.owner}, which this frame already draws without"
                    ) from refusal
                drawn_without.add(refusal.owner)
                self.parts.refused(refusal.owner, frame.extent, refusal.reason)
                if self.parts.finish.drawn_share < 1.0 and refusal.owner == PictureFinish.ANTI_ALIASING:
                    return None  # The next frame is drawn at the picture's size.
                continue
            self.parts.drawn(drawn_with, frame.extent)
            self._warned_of = None
            return CameraFrame(plan, ran, laid_out_ms)

    def hand_on(self, pictured: PicturedCamera, timestamp_ns: "int | None") -> None:
        """Write the pictures of its frame, which ran, to the pins of `pictured`."""
        parts, exported = self.parts, self.program.exported
        for pin, ring, color in (
            (pictured.render, parts.render.ring, SCENE_RENDER_COLOR),
            (pictured.scene_linear, parts.scene_linear.ring, SCENE_LINEAR_COLOR),
            (pictured.video_mask, parts.video_mask.ring, ColorInfo()),
            (pictured.depth, parts.depth.ring, ColorInfo()),
            (pictured.depth_shown, (parts.depth_shown if parts.depth_shown.handed_on else parts.depth).ring, ColorInfo()),
            (pictured.motion, parts.motion.ring, ColorInfo()),
        ):
            pin.write(TextureToWrite.of_texture(exported(ring), color), timestamp_ns=timestamp_ns)
        in_focus, blur = self._focus
        pictured.depth_in_focus.write(in_focus)
        pictured.lens_blur.write(blur)

    def missed_a_frame(self, reason: "str | None" = None) -> None:
        """The node drew a frame without this camera, for `reason` where there is one to warn about, once
        for each: its next frame goes on from none, as what moved since its last is not known."""
        self._frames_missed += 1
        if reason is not None and reason != self._warned_of:
            self._warned_of = reason
            log.warning(f"Scene Render leaves out the picture{self.apart}: it cannot {reason}")

    def let_go(self, uploaded: UploadedDrawing) -> None:
        """Hold nothing more of the GPU's, as the camera is drawn no more."""
        uploaded.let_go_of_the_index_buffer(self.indices)
        self.parts.labels.let_go_of(self.parts.camera)
        self.parts.materialx.mirrored_share_read_by(self.parts.camera, False)
        self.program.let_go()


class CamerasDrawn:
    """The cameras a Scene Render draws, its own first, and each of `more_cameras` while it has it."""

    def __init__(self, parts: FrameParts, kernels: FrameKernels, gpu: KernelsMadeOnce, frame_gpu: KernelsMadeOnce, project_directory: str) -> None:
        """`parts` draw the first camera. The graphics kernels come from `gpu` and the compute kernels
        from `frame_gpu`, which both made the first camera's."""
        self.first = CameraDrawn(parts, kernels)
        self._kernels, self._gpu, self._frame_gpu = kernels, gpu, frame_gpu
        self._project_directory = project_directory
        self._more: "list[CameraDrawn]" = []
        # What each camera but the first hands its pictures on through, kept where it is taken out: the
        # engine holds a ring's textures until the node ends, so one added in its place writes to them.
        self._rings: "dict[tuple[str, str], NodeOutputTextureRing]" = {}

    def take_up(
        self, pictured: PicturedCamera, others: "Sequence[PicturedCamera]", share: float, uploaded: UploadedDrawing
    ) -> "list[tuple[CameraDrawn, PicturedCamera]]":
        """What draws `pictured`, the first camera, and each of `others` this frame, the scene drawn at
        `share` of their pictures' size each way; those drawn no more are let go of."""
        while len(self._more) > len(others):
            self._more.pop().let_go(uploaded)
        while len(self._more) < len(others):
            apart = f" of camera {len(self._more) + 2}"
            self._more.append(CameraDrawn(self._parts_of_another(apart), self._kernels, apart))
        drawn = list(zip([self.first, *self._more], [pictured, *others]))
        # Cameras whose pictures are of one size draw through the same textures.
        drawn_at: "dict[Any, str]" = {}
        for each, its_pictures in drawn:
            each.program.textures_apart = drawn_at.setdefault(each.size_drawn(its_pictures, share), each.apart)
        return drawn

    def draw_the_others(
        self, gpu: Any, seen: SceneSeen, others: "Sequence[tuple[CameraDrawn, PicturedCamera]]", anti_aliased: bool,
        copies_together: Any, timestamp_ns: "int | None",
    ) -> "tuple[list[CameraFrame], BaseException | None]":
        """Draw each of `others` after the first camera's frame, which drew what they read, and hand its
        pictures on: the frames that ran, and the first raise of one dropped for want of room."""
        ran: "list[CameraFrame]" = []
        dropped: "BaseException | None" = None
        for place, (each, pictured) in enumerate(others):
            each.parts.traced.follow_as(self.first.parts.traced)
            if not anti_aliased:
                each.parts.finish.turned_off_anti_aliasing()
            try:
                inputs = each.look(gpu, seen, pictured, None, first=False)
                frame = each.draw(gpu, inputs, seen.wanted, copies_together)
                if frame is None:
                    each.missed_a_frame()
                    continue
                ran.append(frame)
                each.hand_on(pictured, timestamp_ns)
                each.played.the_frame_was_published()
            except CameraNotDrawn as refusal:
                each.missed_a_frame(str(refusal))
            except RuntimeError as refusal:  # What the engine refuses a buffer or a texture with.
                each.missed_a_frame(f"draw its frame: {refusal}")
            except (Exception, KeyboardInterrupt, SystemExit):
                for left_out, _ in others[place:]:
                    left_out.missed_a_frame()
                raise
            except BaseException as raised:
                # Its readers hold every picture of its: a drop, which is no `Exception`, of this camera alone.
                each.missed_a_frame()
                dropped = dropped or raised
        return ran, dropped

    def _parts_of_another(self, apart: str) -> FrameParts:
        """What draws one more camera, sharing with the first what is of the scene."""
        first, gpu = self.first.parts, self._gpu
        occlusion, bounced, reflections = AmbientOcclusion(gpu, self._project_directory), BouncedLight(gpu), SceneReflections(gpu)
        occlusion.own_shader, bounced.glowing_objects = first.occlusion.own_shader, first.bounced.glowing_objects
        # A node may hold only so many textures of one shape, which the stand-ins of all are.
        occlusion.nothing_occluded, bounced.nothing_bounced = first.occlusion.nothing_occluded, first.bounced.nothing_bounced
        reflections.nothing_reflected = first.reflections.nothing_reflected

        def ring_as(picture: str, ring: Any) -> NodeOutputTextureRing:
            if (apart, picture) not in self._rings:
                self._rings[apart, picture] = NodeOutputTextureRing(ring.texture_format, ring.texture_usage)
            return self._rings[apart, picture]

        def another(picture: str) -> ProgramExport:
            return ProgramExport(ring_as(picture, getattr(first, picture).ring))

        return replace(
            first,
            motion=SceneMotion(gpu, ring_as("motion", first.motion.ring)),
            occlusion=occlusion,
            reflections=reflections,
            bounced=bounced,
            traced=TracedLight(gpu, self._frame_gpu, first.traced),
            finish=PictureFinish(gpu),
            wrap=LightWrap(gpu),
            shading_rates=ShadingRates(self._frame_gpu, first.shading_rates.served),
            haze=Haze(gpu),
            render=another("render"),
            scene_linear=another("scene_linear"),
            video_mask=another("video_mask"),
            depth=another("depth"),
            depth_shown=DepthShown(ring_as("depth_shown", first.depth_shown.ring), first.depth_shown),
            surfaces=first.materialx.seen_by_another_camera(),
            camera=f"{first.camera}{apart}",
            materialx_values=ValuesAWireChanges(),
            particles=ParticlesDrawn(),
            color_constants=(PerFrame(b""), PerFrame(b"")),
        )
