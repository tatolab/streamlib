# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The stage camera's frame of a Scene Render laid out as the plan its frame program runs: the
passes in the order they draw, the copies landing the cards' frames ahead of them and carrying the
frame's pictures out after them, each enable flag's state, and which part of the frame owns each
texture the program holds.

The parts a frame may be drawn without are its ambient occlusion, its reflections, its
anti-aliasing, its light wrap, its coarser shading and the depth of what its mirrors show, each held by the program while it is drawn; a part whose
textures the engine could not hold is laid out without for that frame.
"""

from __future__ import annotations

from dataclasses import dataclass, field
from typing import Any

from .materialx_shaders import PIXEL_UNIFORM_BUFFER
from .scene_render_area_lights import AreaLightTable
from .scene_render_card_images import CardLanding
from .scene_render_depth_shown import DepthShown
from .scene_render_finish import PictureFinish
from .scene_render_frame_passes import (
    CARD_LIGHT,
    COPY_OUT,
    DEPTH_ATTACHMENT,
    HDR_COLOR,
    NEARNESS,
    NEARNESS_BEHIND_THE_GLASS,
    NORMALS,
    SURFACE_MOTION,
    SHOWN_AS_IT_ARRIVES,
    VIDEO_LIGHT,
    FinishedLight,
    FramePass,
    ProgramTargets,
    scene_linear_tone_map_pass,
    tone_map_pass,
)
from .scene_render_frame_program import (
    Counts,
    ExtentOf,
    FrameCopy,
    FramePlan,
    PerFrame,
    PerFrameAt,
    ProgramExport,
)
from .scene_render_haze import Haze
from .scene_render_in_view import RangesInView
from .scene_render_particles import ParticlesDrawn
from .scene_render_particles_numbers import ParticlesOfAFrame
from .scene_render_labels import SceneLabels
from .scene_render_lights_at_hand import MOST_LIGHTS_AT_HAND
from .scene_render_light_wrap import LightWrap
from .scene_render_motion import SceneMotion
from .scene_render_bounce import BouncedLight
from .scene_render_occlusion import AmbientOcclusion
from .scene_render_push_constants import push_constants
from .scene_render_reflections import SCENE_REFLECTIONS_NEARNESS_BINDING, SceneReflections
from .scene_render_copies_shadows import CopiesShadows
from .scene_render_shading_rates import ShadingRates
from .scene_render_shadows import Shadows
from .scene_render_traced_light import TracedLight
from .scene_render_traced_shadows import TracedShadows
from .scene_render_traced_soaked_light import TracedSoakedLight
from .scene_render_same_from_frame_to_frame import with_images
from .scene_render_surfaces import CardsLaidOver, SurfacesSeen

#: The part of the frame its own targets belong to, which it cannot be drawn without.
THE_FRAME = "the frame"


def color_pass(
    kernel: Any,
    targets: Any,
    extent: Any,
    constants: Any,
    draw_arguments: "dict[str, Any]",
    keeps_what_is_drawn: bool = False,
) -> FramePass:
    """The pass drawing the scene's camera cards, and its opaque surfaces black, into `targets`
    through `kernel`; over what they hold where `keeps_what_is_drawn`, as its second part does."""
    drawn_over = [targets[HDR_COLOR], targets[SHOWN_AS_IT_ARRIVES], targets[VIDEO_LIGHT], targets[DEPTH_ATTACHMENT]]
    return FramePass(
        "color",
        kernel,
        {
            **draw_arguments,
            "color_targets": drawn_over[:3],
            "extent": extent,
            "push_constants": constants,
            "depth_target": targets[DEPTH_ATTACHMENT],
            **({"keep": drawn_over} if keeps_what_is_drawn else {}),
        },
    )


def cards_laid_over(
    kernel: Any, targets: Any, extent: Any, constants: Any, draw_arguments: "dict[str, Any]", ranges: RangesInView
) -> CardsLaidOver:
    """What draws the color pass's second part through `kernel`, `constants` saying it is, of some of
    the `ranges` the view draws: the camera cards laid over the surfaces in one turn."""

    def drawn(indices: "tuple[int, int]") -> "list[FramePass]":
        turn = ranges.drawn_in_turn(indices)
        # Which ranges those are follows the order, which a turning view changes from frame to frame.
        which = Counts({"first_range": turn["first_range"], "range_count": turn["range_count"]})
        in_turn = {**draw_arguments, "index_ranges": turn["index_ranges"], "draw_counts": which}
        return [color_pass(kernel, targets, extent, constants, in_turn, True)]

    return drawn


@dataclass
class FrameKernels:
    """The kernels a frame draws through beside its parts' own."""

    color: Any
    depth: Any
    tone_map: Any
    scene_linear: Any


@dataclass
class FrameParts:
    """What draws each part of one camera's frame, and the frame's own targets and exports. What is
    of the scene, whichever camera it is seen through, every camera's holds the same of: the shadows,
    the area lights, the materials, the copies, the labels and the environment."""

    shadows: Shadows
    copies_shadows: CopiesShadows
    card_shadows: Any
    area_lights: AreaLightTable
    motion: SceneMotion
    occlusion: AmbientOcclusion
    reflections: SceneReflections
    bounced: BouncedLight
    traced: TracedLight
    finish: PictureFinish
    wrap: LightWrap
    shading_rates: ShadingRates
    haze: Haze
    materialx: Any
    copies: Any
    labels: SceneLabels
    cards_through_the_view: Any
    environment_light: Any
    targets: ProgramTargets
    render: ProgramExport
    scene_linear: ProgramExport
    video_mask: ProgramExport
    depth: ProgramExport
    depth_shown: DepthShown
    #: The draws of the scene's surfaces the camera sees.
    surfaces: SurfacesSeen
    #: What the camera goes by among the node's, as the labels laid over its pictures do.
    camera: str = SceneLabels.STAGE_CAMERA
    materialx_values: "ValuesAWireChanges" = field(default_factory=lambda: ValuesAWireChanges())
    particles: ParticlesDrawn = field(default_factory=ParticlesDrawn)
    # The color pass's constants for each of its two parts, the same markers every frame, so the
    # passes taking them hold from frame to frame.
    color_constants: "tuple[PerFrame, PerFrame]" = field(default_factory=lambda: (PerFrame(b""), PerFrame(b"")))

    def owners(self) -> "dict[str, str]":
        """The part of the frame each texture the program holds belongs to, by its name."""
        owned = {name: THE_FRAME for name in self.targets.names()}
        owned.update({name: AmbientOcclusion.PART for name in self.occlusion.targets.names()})
        owned.update({name: SceneReflections.PART for name in (*self.reflections.names(), *self.traced.reflections.names())})
        owned.update({name: BouncedLight.PART for name in (*self.bounced.names(), *self.traced.bounce.names())})
        owned.update({name: TracedShadows.PART for name in (*self.traced.shadows.names(), *(self.traced.landing.names() if self.traced.landing else ()))})
        owned.update({name: TracedSoakedLight.PART for name in self.traced.soaked.names()})
        finish = self.finish
        owned.update({texture.name: PictureFinish.ANTI_ALIASING for texture in finish.anti_aliasing_textures})
        owned.update({texture.name: LightWrap.PART for texture in self.wrap.steps})
        owned.update({name: Haze.PART for name in self.haze.names()})
        owned[self.particles.covered.told.name] = ParticlesDrawn.PART
        owned.update({name: DepthShown.PART for name in self.depth_shown.names()})
        owned[self.shading_rates.rates.name] = ShadingRates.PART
        return owned

    def refused(self, part: str, extent: "tuple[int, int]", reason: str) -> None:
        """Warn, through the part's own log, that the frame is drawn without `part` at `extent`
        for `reason`, once for the size."""
        if part == AmbientOcclusion.PART:
            self.occlusion.refused(extent, reason)
        elif part == SceneReflections.PART:
            self.reflections.refused(extent, reason)
        elif part == BouncedLight.PART:
            self.bounced.refused(extent, reason)
        elif part == TracedShadows.PART:
            self.traced.shadows.refused(extent, reason)
        elif part == TracedSoakedLight.PART:
            self.traced.soaked.refused(extent, reason)
        elif part == LightWrap.PART:
            self.wrap.refused(extent, reason)
        elif part == Haze.PART:
            self.haze.refused(extent, reason)
        elif part == DepthShown.PART:
            self.depth_shown.refused(extent, reason)
        elif part == ShadingRates.PART:
            self.shading_rates.refused(extent, reason)
        elif part == ParticlesDrawn.PART:
            self.particles.covered.refused(extent, reason)
        else:
            self.finish.refused(part, extent, reason)

    def drawn(self, drawn_with: "set[str]", extent: "tuple[int, int]") -> None:
        """The camera's frame laid out from these was drawn at `extent` with the parts `drawn_with`,
        and is the one before its next."""
        self.finish.drawn(drawn_with, extent)
        self.motion.drawn()
        self.traced.drawn(TracedShadows.PART in drawn_with, BouncedLight.PART in drawn_with, TracedSoakedLight.PART in drawn_with)
        self.depth_shown.drawn(DepthShown.PART in drawn_with)
        for part, drawn_as in (
            (SceneReflections.PART, self.reflections),
            (BouncedLight.PART, self.bounced),
            (AmbientOcclusion.PART, self.occlusion),
            (LightWrap.PART, self.wrap),
            (Haze.PART, self.haze),
        ):
            if part in drawn_with:
                drawn_as.drawn()

    def scene_drawn(self) -> None:
        """Every camera's frame was laid out and drawn: the scene as it was is the one before the next."""
        self.shadows.drawn()
        self.copies.drawn()
        self.traced.scene_drawn()


@dataclass(kw_only=True)
class SceneOfAFrame:
    """What a frame draws of the scene, whichever camera it is seen through."""

    textures: Any
    draw_arguments: "dict[str, Any]"
    card_slots: "tuple[int, int]"
    face_point_count: int
    lit_by: "dict[str, Any]"
    card_landing: "CardLanding"
    exposure: float
    light_wrap: float
    display: str
    shown_through_view: str
    occlusion_radius: float
    # Whether a pass turned on reads the frame before's light, which is kept while one does.
    light_kept: bool
    face_points_imported: "dict[Any, Any]"
    # Each live picture that is a surface's glow, and the number of its material, for the light standing on it.
    glowing_pictures: "list[tuple[Any, int]]"
    # How thick the air's haze is, and the linear color it sends light on in.
    haze: "tuple[float, tuple[float, float, float]]"
    particles: ParticlesOfAFrame = field(default_factory=ParticlesOfAFrame)


@dataclass(kw_only=True)
class FrameInputs(SceneOfAFrame):
    """What one frame of one camera is laid out from: `extent`, the size its scene is drawn at, and
    `picture_extent`, that of the pictures it hands on."""

    extent: "tuple[int, int]"
    picture_extent: "tuple[int, int]"
    view: Any
    # What the depth and normals pass binds beside the draw arguments to measure the motion by.
    frame_before: "dict[str, Any]"
    constants: PerFrame
    # What a draw of the whole scene takes to draw what the view may see alone.
    in_view: "dict[str, Any]"
    ranges_in_view: RangesInView
    # Whether this is the first camera drawn of the frame, whose passes land the cards' frames and draw
    # the shadows and the rest every camera reads.
    draws_what_every_camera_reads: bool = True


#: How soon after a pass's values changed they change again for a wire to be what changes them, and
#: how long they stay taken per frame once they stop, in frames.
_FRAMES_BETWEEN_WIRED_VALUES = 8
_FRAMES_A_WIRE_IS_WAITED_FOR = 240


class ValuesAWireChanges:
    """Which MaterialX passes' values change from frame to frame, as one a wire drives does. Values
    declared with the frame program have it declared again when they change: once for an edit, but
    never frame after frame."""

    def __init__(self) -> None:
        self._frame = 0
        # By the pass, the values it last took and the frame they last changed in.
        self._last: "dict[Any, tuple[bytes, int]]" = {}
        # By the pass, the frame its values, changing as a wire changes them, last changed in.
        self._changing: "dict[Any, int]" = {}

    def begin_a_frame(self) -> None:
        self._frame += 1

    def changes(self, drawn_by: Any, values: bytes) -> bool:
        """Whether `values`, which the pass `drawn_by` takes this frame, are of those that change."""
        last, changed_in = self._last.get(drawn_by, (values, -_FRAMES_A_WIRE_IS_WAITED_FOR))
        if last != values:
            if self._frame - changed_in <= _FRAMES_BETWEEN_WIRED_VALUES or drawn_by in self._changing:
                self._changing[drawn_by] = self._frame
            changed_in = self._frame
        self._last[drawn_by] = (values, changed_in)
        if self._frame - self._changing.get(drawn_by, self._frame) > _FRAMES_A_WIRE_IS_WAITED_FOR:
            del self._changing[drawn_by]
        return drawn_by in self._changing


def with_wired_values_per_frame(passes: "list[FramePass]", wired: ValuesAWireChanges) -> "list[FramePass]":
    """`passes`, each whose uniform buffer is declared once with the eye written into it per frame
    taking it whole per frame instead where `wired` finds its other values change from frame to
    frame too. Every other pass is handed on as it is."""
    laid_out = []
    # By the values several passes take, the one value they take per frame.
    written: "dict[int, PerFrame]" = {}
    for place, each in enumerate(passes):
        values = each.arguments["bindings"].get(PIXEL_UNIFORM_BUFFER)
        if isinstance(values, PerFrameAt) and wired.changes((place, id(each.kernel)), values.data):
            bindings = {**each.arguments["bindings"], PIXEL_UNIFORM_BUFFER: written.setdefault(id(values), PerFrame(values.written()))}
            each = FramePass(each.name, each.kernel, {**each.arguments, "bindings": bindings}, each.enabled_by, each.draws)
        laid_out.append(each)
    return laid_out


def editor_view_light_passes(
    gpu: Any,
    color_kernel: Any,
    parts: FrameParts,
    targets: Any,
    extent: Any,
    view: Any,
    textures: Any,
    constants: "tuple[PerFrame, PerFrame]",
    draw_arguments: "dict[str, Any]",
    lit_by: "dict[str, Any]",
    in_view: "dict[str, Any]",
    ranges_in_view: RangesInView,
) -> "tuple[list[FramePass], dict[str, bool]]":
    """The passes drawing the light of `textures`, seen through the editor's `view`, into `targets`, and
    whether each flag they name is on, lit by what `lit_by` binds, `constants` the color pass's for each of
    its two parts, and `in_view` what a draw of the whole scene takes to draw what the view may see alone,
    by `ranges_in_view`: without
    ambient occlusion, reflections or bounced light, and without the depth of what is behind glass."""
    copies, surfaces = parts.copies, parts.materialx.in_the_editor_view
    parts.materialx.plan(gpu, surfaces, textures, view, copies.of_each_object)
    parts.materialx.surfaces.values_built_in.leave_the_lamps_in(())
    nothing_reflected = parts.reflections.binding(gpu)
    drawn = surfaces.passes(
        gpu, draw_arguments, targets, extent, constants[0],
        {**lit_by, **parts.occlusion.binding(gpu, False), **nothing_reflected, **parts.bounced.binding(gpu), **parts.traced.shadows.binding(gpu, False)}, view[1],
        copies.of_each_object, nothing_reflected[SCENE_REFLECTIONS_NEARNESS_BINDING],
        cards_laid_over(color_kernel, targets, extent, constants[1], {**draw_arguments, **in_view}, ranges_in_view),
    )
    color = copies.with_the_copies(color_pass(color_kernel, targets, extent, constants[0], {**draw_arguments, **in_view}))
    return [*color, *drawn], surfaces.enabled


def lay_out_the_frame(
    gpu: Any, kernels: FrameKernels, parts: FrameParts, drawn_with: "set[str]", frame: FrameInputs
) -> "tuple[FramePlan, set[str]]":
    """The plan of `frame` drawn with the parts `drawn_with`, and the parts it draws."""
    targets, extent, view = parts.targets, frame.extent, frame.view
    glowing_parts: Any = None
    if BouncedLight.PART in drawn_with:
        try:
            glowing_parts = parts.bounced.glowing_objects.texture(gpu, frame.textures, parts.copies)
        except RuntimeError as refusal:
            parts.refused(BouncedLight.PART, extent, str(refusal))
            drawn_with = drawn_with - {BouncedLight.PART}
    whole, whole_picture = ExtentOf(), ExtentOf(of_the_picture=True)
    # `None` where the scene is drawn as large as the picture, and nothing is enlarged.
    rebuilt_at = None if frame.picture_extent == extent else frame.picture_extent
    motion = parts.motion.whole_picture if rebuilt_at is None else parts.motion.drawn_smaller
    finish, reflections = parts.finish, parts.reflections
    occluded = AmbientOcclusion.PART in drawn_with
    occlusion_passes = parts.occlusion.passes(targets, extent, view, frame.occlusion_radius) if occluded else []
    # The finish after the color pass: its light anti-aliased, the color pass drawing with the
    # anti-aliasing's jitter.
    if PictureFinish.ANTI_ALIASING in drawn_with:
        anti_aliasing_passes, finished_light = finish.anti_aliasing_passes(
            targets, extent, view, frame.exposure, motion, parts.motion.view_before is not None, rebuilt_at
        )
    else:
        finish.not_anti_aliased_this_frame()
        anti_aliasing_passes, finished_light = [], FinishedLight.drawn_into(targets)
    # The frame before's light, which the reflections and the bounced light read, and this one's
    # kept for the frame after, though this frame is drawn without them.
    light_kept: "list[FrameCopy]" = []
    before: "tuple[Any, Any]" = (None, None)
    if frame.light_kept:
        light_kept = finish.keep_this_frames_light(gpu, finished_light.light, extent, view)
        light_before, viewed_before = finish.light_the_frame_before(extent)
        # Cut to another scene or camera, the light kept is another picture's.
        before = (light_before, viewed_before if parts.motion.view_before is not None else None)
    else:
        finish.let_go_of_the_light_kept()
    scene_bindings = {**frame.draw_arguments["bindings"], **frame.lit_by}
    hazed = Haze.PART in drawn_with
    reflection_passes, traced, by_rays, how_far = [], False, None, None
    if SceneReflections.PART in drawn_with:
        by_rays = parts.traced.reflections.of_a_frame(
            targets, extent, view, before, scene_bindings, frame.constants, frame.haze if hazed else (0.0, (0.0, 0.0, 0.0))
        )
        how_far = parts.depth_shown.kept_by_the_march(gpu) if DepthShown.PART in drawn_with else None
        reflection_passes, traced = reflections.passes(
            targets, extent, view, before, finish.anti_aliases_this_frame, by_rays, how_far
        )
    handed_on_nearness = targets[NEARNESS] if rebuilt_at is None else finish.enlarged_nearness
    shown_passes, shown_copies = (
        parts.depth_shown.passes(gpu, targets, view, handed_on_nearness, None if by_rays is None else by_rays.rays_met, traced)
        if how_far is not None and reflection_passes
        else ([], [])
    )
    bounce_passes, bounced = (
        parts.bounced.passes(
            targets, extent, view, before, frame.exposure, glowing_parts,
            parts.traced.bounce.passes(targets, extent, view, before, frame.exposure, motion, scene_bindings, frame.constants),
        )
        if BouncedLight.PART in drawn_with
        else ([], False)
    )
    traces = TracedShadows.PART in drawn_with
    traced_passes = (
        parts.traced.shadows.passes(
            targets, extent, view, motion, parts.motion.view_before is not None,
            scene_bindings, frame.constants,
        )
        if traces
        else []
    )
    surfaces, copies = parts.surfaces, parts.copies
    parts.materialx.mirrored_share_read_by(parts.camera, {DepthShown.PART, SceneReflections.PART} <= drawn_with)
    parts.materialx.plan(gpu, surfaces, frame.textures, view, copies.of_each_object)
    # The color pass draws in two parts around the passes drawing the opaque surfaces, the second in
    # turns with those drawing the see-through ones.
    color_constants, laid_over_constants = parts.color_constants
    for part, held in enumerate(parts.color_constants):
        held.data = push_constants(
            frame.textures, finish.color_view(view, extent), frame.card_slots, frame.face_point_count,
            bool(part), jitter_phase=finish.jitter_phase,
            drawn_share=finish.drawn_share,
        )
    wrapped = LightWrap.PART in drawn_with
    wrap_passes, around = parts.wrap.passes(finished_light) if wrapped else ([], None)
    card_pass = parts.cards_through_the_view.pass_for(
        gpu, frame.display, frame.shown_through_view, parts.render, targets[CARD_LIGHT], whole_picture
    )
    if card_pass is not None and isinstance(card_pass.arguments.get("push_constants"), bytes):
        card_pass = FramePass(
            card_pass.name, card_pass.kernel, {**card_pass.arguments, "push_constants": PerFrame(card_pass.arguments["push_constants"])}
        )
    # What the passes ahead of the surfaces' found of their light.
    found_ahead = {
        **parts.occlusion.binding(gpu, occluded),
        **reflections.binding(gpu, targets[NEARNESS] if reflection_passes else None, traced),
        **parts.bounced.binding(gpu, targets[NEARNESS] if bounce_passes else None, bounced),
        **parts.traced.shadows.binding(gpu, traces),
    }
    scene_draw_arguments, constants = frame.draw_arguments, frame.constants
    # Told by the anti-aliased frame before, of the size this one is drawn at.
    told_by_the_light_before = ShadingRates.PART in drawn_with and finish.anti_aliases_this_frame and rebuilt_at is None
    coarser = told_by_the_light_before and parts.shading_rates.served
    rates_passes: "list[FramePass]" = []
    surface_draw_arguments = scene_draw_arguments
    if coarser:
        light_before, viewed_before = finish.light_the_frame_before(extent)
        rates_passes.append(
            parts.shading_rates.pass_telling_them(
                light_before, motion, targets[SURFACE_MOTION], extent, frame.exposure, viewed_before is not None
            )
        )
        surface_draw_arguments = {**scene_draw_arguments, "shading_rates": parts.shading_rates.rates}
    parts.materialx_values.begin_a_frame()
    from_behind = TracedSoakedLight.PART in drawn_with
    light_from_behind = parts.traced.soaked.passes(gpu, targets, extent, view, scene_bindings, constants) if from_behind else []
    they_land = traces and parts.traced.finds_every_shadow and len(frame.textures.lights) <= MOST_LIGHTS_AT_HAND
    landing = parts.traced.landing if they_land else None
    built_in = parts.materialx.surfaces.values_built_in
    built_in.leave_the_lamps_in(tuple(landing.left.held.values()) if landing is not None else ())
    surface_passes = with_wired_values_per_frame(
        surfaces.passes(
            gpu, surface_draw_arguments, targets, whole, color_constants, {**frame.lit_by, **found_ahead}, view[1],
            copies.of_each_object, targets[NEARNESS_BEHIND_THE_GLASS if surfaces.some_glass_hides_its_depth else NEARNESS],
            cards_laid_over(kernels.color, targets, whole, laid_over_constants, {**scene_draw_arguments, **frame.in_view}, frame.ranges_in_view),
            light_from_behind, finish.jitter_phase if finish.anti_aliases_this_frame else None,
        ),
        parts.materialx_values,
    )
    if landing is not None and built_in.lamps_are_left:
        read = {**scene_bindings, **found_ahead, **parts.traced.shadows.seen}
        rates = parts.shading_rates.rates if coarser else None
        lands = landing.passes(read, targets, parts.traced.shadows.halvings, constants, rates)
        surface_passes[surfaces.opaque_drawn:surfaces.opaque_drawn] = lands
        surface_passes.insert(0, landing.leaving_nothing(whole))
    haze_passes = parts.haze.passes(targets, extent, view, frame.haze, scene_bindings, constants) if hazed else []
    # Planned first, as the passes drawing them read which are covered.
    covering_passes = parts.particles.covered.passes(
        gpu, parts.traced.covering_particles, frame.particles, parts.traced.structure, targets[NEARNESS], view, frame.constants.data
    )
    # Over the finished light, as they are gone too soon for the anti-aliasing to follow.
    particle_passes = parts.particles.passes(
        gpu, frame.particles, targets, finished_light.light, handed_on_nearness,
        frame.picture_extent, view, frame.haze[0] if hazed else 0.0, scene_bindings, constants,
    )
    tone_mapped = tone_map_pass(
        kernels.tone_map,
        parts.render,
        whole_picture,
        frame.exposure,
        (
            finished_light,
            around if wrapped else finished_light.light,
            frame.light_wrap if wrapped else 0.0,
        ),
        parts.environment_light.backdrop(gpu, view),
    )
    # The depth of what is behind the glass is drawn as the picture's is, ahead of it, over what of
    # its targets the picture's own draws again.
    depths = [(targets[NEARNESS], constants)]
    if surfaces.some_glass_hides_its_depth:
        behind = push_constants(
            frame.textures, view, frame.card_slots, frame.face_point_count, what_is_behind_the_glass=True,
            drawn_share=finish.drawn_share,
        )
        depths.insert(0, (targets[NEARNESS_BEHIND_THE_GLASS], PerFrame(behind)))
    # Each pass drawing the scene draws each instanced object's copies after it.
    # A shadow is of a surface's shape, whatever its colors, and the shadows take the most draws.
    cast_from = with_images(scene_draw_arguments["bindings"], [0, *frame.textures.images_of_the_shapes])
    casting = {**scene_draw_arguments, "bindings": cast_from}
    read_by_every_camera = (
        [
            *parts.traced.passes(scene_draw_arguments["bindings"]),
            *parts.shadows.pass_while_stale(casting, constants),
            *parts.copies_shadows.passes(copies, parts.shadows, casting, constants),
            *parts.card_shadows.passes(scene_draw_arguments, constants),
            *parts.area_lights.passes(frame.glowing_pictures),
        ]
        if frame.draws_what_every_camera_reads
        else []
    )
    landing = frame.card_landing if frame.draws_what_every_camera_reads else CardLanding([], {}, {})
    passes = [
        *read_by_every_camera,
        *(
            drawn
            for nearness, drawn_with_constants in depths
            for drawn in copies.with_the_copies(
                FramePass(
                    "depth and normals",
                    kernels.depth,
                    {
                        **scene_draw_arguments,
                        **frame.in_view,
                        "bindings": {**scene_draw_arguments["bindings"], **frame.frame_before},
                        "color_targets": [nearness, targets[NORMALS], targets[SURFACE_MOTION]],
                        "extent": whole,
                        "push_constants": drawn_with_constants,
                        "depth_target": targets[DEPTH_ATTACHMENT],
                    },
                )
            )
        ),
        parts.motion.whole_picture_pass(targets, motion),
        *(
            [finish.enlarging_pass(targets[NEARNESS], motion, parts.motion.whole_picture, rebuilt_at)]
            if rebuilt_at is not None
            else []
        ),
        *occlusion_passes,
        *covering_passes,
        *parts.particles.ripple_passes(gpu, frame.particles, targets, targets[NEARNESS], extent, whole, view, scene_bindings, constants),
        *reflection_passes,
        *bounce_passes,
        *traced_passes,
        *rates_passes,
        *copies.with_the_copies(
            color_pass(kernels.color, targets, whole, color_constants, {**scene_draw_arguments, **frame.in_view})
        ),
        *surface_passes,
        *haze_passes,
        *shown_passes,
        *anti_aliasing_passes,
        *particle_passes,
        *wrap_passes,
        tone_mapped,
        # A card's video as that picture shows it, taken through the inverse of the view the
        # scene-linear picture is shown through: timed with the tone map, as is the scene-linear
        # picture drawn beside it.
        *([card_pass] if card_pass is not None else []),
        scene_linear_tone_map_pass(
            kernels.scene_linear,
            tone_mapped,
            parts.scene_linear,
            parts.video_mask,
            targets[CARD_LIGHT] if card_pass is not None else None,
        ),
        # The labels last, over the pictures as they are handed on; seen through glass that hides
        # the depth of what is behind it.
        *parts.labels.passes(
            gpu, view, frame.picture_extent, whole_picture,
            targets[NEARNESS_BEHIND_THE_GLASS if surfaces.some_glass_hides_its_depth else NEARNESS],
            parts.render, parts.scene_linear, parts.video_mask, parts.camera,
        ),
    ]
    drawn = {THE_FRAME}
    drawn |= {AmbientOcclusion.PART} if occluded else set()
    drawn |= {PictureFinish.ANTI_ALIASING} if anti_aliasing_passes else set()
    drawn |= {SceneReflections.PART} if reflection_passes else set()
    drawn |= {BouncedLight.PART} if bounce_passes else set()
    drawn |= {TracedShadows.PART} if traces else set()
    drawn |= {TracedSoakedLight.PART} if light_from_behind else set()
    drawn |= {LightWrap.PART} if wrapped else set()
    drawn |= {Haze.PART} if hazed else set()
    drawn |= {DepthShown.PART} if shown_passes else set()
    drawn |= {ShadingRates.PART} if coarser else set()
    return FramePlan(
        passes,
        # The cards' newest frames, landed ahead of the passes that read them.
        copies_before=landing.copies,
        # Copied out: the next frame's reflections and bounce read the light, and other processes the depth.
        copies_after=[*light_kept, FrameCopy(handed_on_nearness, parts.depth, COPY_OUT), *shown_copies],
        extent=extent,
        picture_extent=rebuilt_at,
        enabled={
            **parts.shadows.enabled,
            **parts.traced.enabled,
            SceneReflections.FLAG: traced,
            BouncedLight.FLAG: bounced,
            **surfaces.enabled,
            **landing.enabled,
        },
        imported={**landing.imported, **frame.face_points_imported},
        owners=parts.owners(),
    ), drawn
