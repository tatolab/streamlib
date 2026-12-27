# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The draws of every surface a Scene Render draws, each through the shader MaterialX writes for it.

The surfaces of one kind (`SurfaceKind`) share a shader. Preview Surfaces' shaders hold the values of
many surfaces, each read by the material of the fragment drawn, so one draw draws many of them. A
pass after the color pass draws the opaque meshes of the surfaces of each kind over the black the
color pass left at their depth, then the see-through meshes, farthest first, each run of them of one
kind in one draw laid over what is behind it, glass showing it bent and tinted. The color pass draws
the soft edges of its camera cards between them, each in its place from the farthest to the nearest.
An instanced object's copies are drawn in a draw of their own for each kind of its surfaces.

A shader is generated and its kernel built off the frame. Until a kind's kernel is ready, and for
good where it cannot be made, its surfaces are drawn matte. The see-through ones are all matte while
one of their kinds is being built, so what is behind what never depends on which is ready.
"""

from __future__ import annotations

import struct
import time
from collections import Counter
from concurrent.futures import Future, ThreadPoolExecutor
from dataclasses import dataclass, field, replace
from operator import is_
from typing import Any, Callable, Mapping

from tatolab.sdk import log

from .materialx_shaders import PIXEL_UNIFORM_BUFFER, GeneratedMaterialShader, SceneRenderBindings
from .preview_surface_materialx import fed_by_pictures, images_of, values_of_a_draw, where_the_eye_lies
from .scene_render_color_pass_outputs import COLOR_PASS_OUTPUT_FORMATS
from .scene_render_cut_outs import CutOuts, may_be_cut_out
from .scene_render_dome_suns import SUNS_SPECULAR_BINDING
from .scene_render_frame_passes import (
    DEPTH_ATTACHMENT,
    HDR_COLOR,
    HDR_COLOR_FORMAT,
    SHOWN_AS_IT_ARRIVES,
    VIDEO_LIGHT,
    FramePass,
)
from .scene_render_frame_program import Choice, Counts, ExtentOf, HistoryView, PerFrame, PerFrameAt
from .scene_render_glass import MOST_COPIES_BEHIND_THE_GLASS, LightBehindTheGlass, copies_before, hides_its_depth
from .scene_render_images import CLAMPED_IMAGES_BINDING, IMAGES_BINDING
from .scene_render_instances import DRAWS_OF_ONE_KERNEL_IN_A_BATCH, CopiesOfAnObject
from .scene_render_matte import MatteKernels
from .scene_render_own_shadows import OwnShadowsOfMaterials
from .scene_render_see_through import (
    INDEX_BYTES,
    LaidOverTurn,
    in_at_most,
    indices_of,
    joined_runs,
    laid_over_in_turn,
    see_through_farthest_first,
    what_changed,
)
from .scene_render_shadows import SHADOW_ATLAS_BINDING
from .scene_render_surface_shaders import (
    MaterialXDocument,
    Matte,
    SurfaceKind,
    document_images,
    generated_shader,
    shader_of,
    surface_fragment,
    values_of_a_surface,
    within_the_images,
)
from .scene_render_targets import COLOR_BLEND

#: Draws the camera cards the color pass lays over the opaque surfaces in one turn: what the index
#: buffer holds from a first index, so many.
CardsLaidOver = Callable[["tuple[int, int]"], "list[FramePass]"]

#: The most draws of see-through surfaces of one kind a frame takes, each batch of them a kernel of
#: its own: past it, surfaces are drawn with others of their kind rather than wholly by their place.
MOST_LAID_OVER_DRAWS_OF_A_KIND = 4 * DRAWS_OF_ONE_KERNEL_IN_A_BATCH


@dataclass
class _Draw:
    """One draw of surfaces of one kind: the index of the first surface's material, each surface by
    its material's index, the corners drawn in order, whether the light behind it is copied ahead
    of it, which turn of what is laid over the opaque surfaces it is of, for a see-through one, and
    the instanced object it draws the copies of, where it does."""

    kind: SurfaceKind
    first_material: int
    rows: "dict[int, dict[str, Any]]" = field(default_factory=dict)
    corners: "list[tuple[int, int]]" = field(default_factory=list)
    copied_before: bool = False
    turn: int = 0
    copies_of: "int | None" = None
    #: The images its shader reads, its own surfaces' and the lights', or `None` for any of them.
    images: "list[int] | None" = None
    #: Which of its kind's kernels it draws with, one drawing only so often in a batch.
    kernel: int = 0
    #: What it was last drawn with, and the pass and what else that made.
    drawn: "_Drawn | None" = None


@dataclass(eq=False)
class _TakenByEveryDraw:
    """What the passes of a view's draws take alike, the same object for as long as frames bring the
    same: their bindings, those of glass beside, their other arguments and the targets they draw into."""

    bindings: "dict[str, Any]"
    behind_the_glass: "dict[str, Any]"
    arguments: "dict[str, Any]"
    targets: "dict[str, Any]"


@dataclass(eq=False)
class _Drawn:
    """A draw's pass, made with `made_with`; where some of it may be cut out, the arguments its solid
    parts are drawn with; and what its values are held by."""

    made_with: "tuple[Any, ...]"
    drawn_by: FramePass
    solid_parts: "dict[str, Any] | None"
    values_held_by: Any


class Surfaces:
    """The surfaces of the drawing a Scene Render draws, and each kind it has met: its shader
    generated once on `generating`, its kernels asked for once with `kernel_arguments`."""

    def __init__(
        self,
        kernel_arguments: "dict[str, Any]",
        bindings: SceneRenderBindings,
        generating: ThreadPoolExecutor,
        warn_once: "Callable[[str], None]",
        most_images: int,
        own_shadows: OwnShadowsOfMaterials,
        matte: MatteKernels,
        cut_outs: CutOuts,
    ) -> None:
        self._kernel_arguments = kernel_arguments
        self._bindings = bindings
        self._generating = generating
        self._warn_once = warn_once
        self._most_images = most_images
        self._own_shadows = own_shadows
        self._matte = matte
        self.cut_outs = cut_outs
        self._generated: "dict[SurfaceKind, Future[tuple[GeneratedMaterialShader, float]]]" = {}
        # Each kernel asked for, by its kind and which of the kind's it is.
        self._requests: "dict[tuple[SurfaceKind, int], Any]" = {}
        self._asked_at: "dict[SurfaceKind, float]" = {}
        self._failed: "set[SurfaceKind]" = set()
        self.behind_the_glass = LightBehindTheGlass()
        # The drawing whose surfaces were last read and the live pictures its inputs were read with.
        self._rows_of: Any = None
        self._rows_with: "dict[tuple[str, str], int]" = {}
        # Each surface as the drawing holds it, and as the live pictures feed it.
        self._from_the_files: "list[dict[str, Any]]" = []
        self._from_the_pictures: "list[dict[str, Any]]" = []
        #: The drawing's see-through meshes, as `DrawingTextures.see_through` lists them anew each time.
        self.see_through: "list[Any]" = []
        #: Each surface as this frame draws it.
        self.rows: "list[dict[str, Any]]" = []
        #: The kind each surface's opaque meshes and its see-through ones draw through, by its
        #: material's index, and the image each texture of a document is read from.
        self.kinds: "dict[tuple[int, bool], SurfaceKind]" = {}
        self.images_read: "dict[int, dict[str, int]]" = {}
        # The images each material's and the lights' records name.
        self._images_of_materials: "list[list[int]]" = []
        self._images_of_lights: "list[int]" = []
        #: Changes with the surfaces' values, and with what each draws through.
        self.values_changed = 0
        self.drawn_otherwise = 0
        # Each surface's kinds, by its row, and whether every one's kernel is ready or cannot be.
        self._kinds_of_rows: "dict[int, list[SurfaceKind]]" = {}
        self._settled = False

    def take_up(self, gpu: Any, textures: Any, pictures: "Mapping[tuple[str, str], int]" = {}) -> None:
        """Find what each surface of `textures` draws through this frame, asking for the shader and
        kernel of each kind met for the first time, each input `pictures` names by its material's
        path and its name fed by the image it holds, once the kernel reading it is ready."""
        if self._rows_of is not textures or self._rows_with != pictures:
            self._rows_of, self._rows_with, self.see_through = textures, dict(pictures), textures.see_through
            self._images_of_materials, self._images_of_lights = textures.images_read
            self._from_the_files = [
                *(within_the_images(row, self._most_images, self._warn_once) for row in textures.preview_surface_materials),
                *textures.materialx_materials,
            ]
            self._from_the_pictures = [
                fed_by_pictures(row, pictures, self._warn_once) if pictures and "model" in row else row
                for row in self._from_the_files
            ]
            self._kinds_of_rows = {id(row): _kinds_of(row) for row in [*self._from_the_files, *self._from_the_pictures]}
            self._settled = False
            self.values_changed += 1
        if self._settled:
            return
        rows, kinds, images_read = [], {}, {}
        for fed, own in zip(self._from_the_pictures, self._from_the_files):
            row = fed if fed is own or self._kinds_ready(gpu, fed) else own
            rows.append(row)
            for kind in self._kinds_of_rows[id(row)]:
                material = row["index"]
                if self._drawn_through(gpu, kind) and self._reads_its_images(kind, row, images_read):
                    kinds[material, kind.see_through] = kind
                else:
                    kinds[material, kind.see_through] = SurfaceKind(Matte(), kind.see_through)
        waiting = [
            kind
            for kind in {kind for of_a_row in self._kinds_of_rows.values() for kind in of_a_row}
            if kind not in self._failed and not self._drawn_through(gpu, kind) and kind not in self._failed
        ]
        self._settled = not waiting
        if any(kind.see_through for kind in waiting):
            kinds.update({at: SurfaceKind(Matte(), True) for at in kinds if at[1]})
        if kinds != self.kinds or images_read != self.images_read or [id(row) for row in rows] != [id(row) for row in self.rows]:
            self.drawn_otherwise += 1
        self.rows, self.kinds, self.images_read = rows, kinds, images_read

    def _kinds_ready(self, gpu: Any, row: "dict[str, Any]") -> bool:
        return all([self._drawn_through(gpu, kind) for kind in self._kinds_of_rows[id(row)]])

    def _drawn_through(self, gpu: Any, kind: SurfaceKind) -> bool:
        """Whether the kernel of `kind`, and the copy it reads where it shows what is behind it, is
        ready, asking for each the first time."""
        copied = not kind.draws_glass or self._the_copy_is_ready(gpu, kind)
        return self.kernel_ready(gpu, kind) and copied

    def _reads_its_images(
        self, kind: SurfaceKind, row: "dict[str, Any]", images_read: "dict[int, dict[str, int]]"
    ) -> bool:
        """Whether every texture the shader of `row`, of `kind`, reads has an image, kept in
        `images_read`: a Preview Surface's are in its row."""
        if not isinstance(kind.shader, MaterialXDocument):
            return True
        shader = self.shader(kind)
        pictures = {name: image for (path, name), image in self._rows_with.items() if path == row["path"]}
        for name in pictures:
            members = shader.members_by_input.get(name.replace(":", "/"), ())
            if not any(member in shader.textures for member in members):
                self._warn_once(
                    f"Scene Render feeds no picture into {name!r} of {row['path']}: its document has no such image"
                )
        try:
            images_read[row["index"]] = document_images(shader, row["images"], pictures, self._most_images)
        except Exception as failure:
            self._warn_once(f"Scene Render draws the MaterialX material {row['path']} matte: {failure}")
            return False
        return True

    def shader(self, kind: SurfaceKind) -> GeneratedMaterialShader:
        """The shader of `kind`, whose kernel is ready."""
        return self._generated[kind].result()[0]

    def slots(self, kind: SurfaceKind) -> "float":
        """How many materials, in a row by their index, one draw of `kind` draws the surfaces of."""
        if isinstance(kind.shader, Matte):
            return float("inf")
        return max(self.shader(kind).slots, 1)

    def values(self, draw: _Draw) -> bytes:
        """The values the shader of `draw` draws its surfaces with, the eye's position left out."""
        shader = self.shader(draw.kind)
        packed = {
            material: values_of_a_surface(shader, row, self.images_read.get(material, {}))
            for material, row in draw.rows.items()
        }
        return values_of_a_draw(shader, draw.first_material, packed) if shader.slots else packed[draw.first_material]

    def images_of(self, draw: _Draw) -> "list[int] | None":
        """The images the shader of `draw` reads: the first, which the engine binds in place of any
        left out, those its surfaces read, and the lights'; `None` for a matte one, which draws
        surfaces of every material."""
        if isinstance(draw.kind.shader, Matte):
            return None
        read = {0, *self._images_of_lights}
        for material, row in draw.rows.items():
            read.update(self.images_read.get(material, {}).values() if "document" in row else images_of(row))
            # A row of no material, the surfaces bound to none, has no record.
            if 0 <= material < len(self._images_of_materials):
                read.update(self._images_of_materials[material])
        return sorted(read)

    def kernel(self, gpu: Any, draw: _Draw) -> Any:
        """The kernel `draw` draws with, which is ready, with the project's own shadows once that
        one is."""
        kind = draw.kind
        if isinstance(kind.shader, Matte):
            return self._matte.drawing(kind.see_through)
        built_in = self._requests[kind, draw.kernel].kernel()
        if not self._own_shadows.followed:
            return built_in
        arguments = self._arguments_of_the_kernel(kind, draw.kernel)
        return self._own_shadows.kernel(
            gpu,
            (kind, draw.kernel),
            built_in,
            lambda shadow_read: surface_fragment(
                kind, self.shader(kind), replace(self._bindings, shadow_read=shadow_read)
            ),
            {**arguments, "label": f"{arguments['label']} with the project's shadows"},
        )

    def kernel_ready(self, gpu: Any, kind: SurfaceKind, number: int = 0) -> bool:
        """Whether kernel `number` of `kind` is ready, its shader generated and it asked for the
        first time; never once generating or building it failed."""
        if isinstance(kind.shader, Matte):
            return number == 0
        if kind in self._failed:
            return False
        generating = self._generated.get(kind)
        if generating is None:
            self._generated[kind] = self._generating.submit(_generate, kind)
            return False
        if not generating.done():
            return False
        if generating.exception() is not None:
            self._fail(kind, generating.exception())
            return False
        request = self._requests.get((kind, number))
        if request is None:
            shader, generated_in_ms = generating.result()
            try:
                fragment = surface_fragment(kind, shader, self._bindings)
            except Exception as failure:
                self._fail(kind, failure)
                return False
            if number == 0:
                self._asked_at[kind] = time.perf_counter()
                log.info(f"Scene Render generated the MaterialX shader of {kind.named} in {generated_in_ms:.0f} ms")
            request = gpu.request_graphics_kernel(
                fragment_source=fragment, **self._arguments_of_the_kernel(kind, number)
            )
            self._requests[kind, number] = request
            return False
        if request.state == "refused":
            self._fail(kind, request.refusal)
            return False
        if request.state != "ready":
            return False
        if kind in self._asked_at:
            log.info(
                f"Scene Render draws {kind.named} through their MaterialX shader, its kernel ready "
                f"{(time.perf_counter() - self._asked_at.pop(kind)) * 1000.0:.0f} ms after it was asked for"
            )
        return True

    def _the_copy_is_ready(self, gpu: Any, kind: SurfaceKind) -> bool:
        """Whether the kernel copying the light behind the glass of `kind` is built."""
        try:
            return self.behind_the_glass.ready(gpu)
        except RuntimeError as failure:
            self._fail(kind, failure)
            return False

    def _arguments_of_the_kernel(self, kind: SurfaceKind, number: int) -> "dict[str, Any]":
        """What kernel `number` of `kind` is built with beside its fragment stage: its label tells it
        from the others of its kind: the engine hands kernels of one label and shader back as one."""
        shader = self.shader(kind)
        # The engine refuses a sampler for a binding the shader does not read.
        unread = {
            *(() if shader.reflects else (self._bindings.specular, SUNS_SPECULAR_BINDING)),
            *(() if shader.lit_by_lights else (SHADOW_ATLAS_BINDING,)),
        }
        samplers = {name: sampler for name, sampler in self._kernel_arguments["samplers"].items() if name not in unread}
        return {
            "color_attachment_formats": COLOR_PASS_OUTPUT_FORMATS if kind.see_through else [HDR_COLOR_FORMAT],
            "label": f"materialx {kind.named}{' see-through' if kind.see_through else ''}{f' {number + 1}' if number else ''}",
            **self._kernel_arguments,
            "samplers": samplers,
            **({"color_blend": COLOR_BLEND} if kind.see_through else {}),
        }

    def _fail(self, kind: SurfaceKind, failure: object) -> None:
        self._failed.add(kind)
        self._warn_once(f"Scene Render draws {kind.named} matte: {failure}")


class SurfacesSeen:
    """The draws of `surfaces` in one view, which hold while it, and they, stay as they are."""

    def __init__(self, surfaces: Surfaces) -> None:
        self._surfaces = surfaces
        # The index buffer every draw reads its corners from, each from where its own start, and
        # the runs of corners it holds, none where they are not known.
        self._index_buffer: Any = None
        self._corners_held: "list[tuple[int, int]]" = []
        self._draws: "list[_Draw]" = []
        self._planned_from: Any = None
        self._ordered_from: Any = None
        # The cards the color pass draws in each turn of what is laid over the opaque surfaces.
        self._cards_of_each_turn: "list[tuple[int, int] | None]" = [None]
        #: Whether some of the glass drawn is what the depth pass draws there.
        self.some_glass_hides_its_depth = False
        # The values of each draw, by its kind and surfaces, packed once for the surfaces' values, and
        # the eye every one is seen from, written into them each frame.
        self._values_of_draws: "dict[Any, PerFrame | PerFrameAt]" = {}
        self._values_from = 0
        self._eye = PerFrame(b"")
        # The opaque draws, which hold whatever the eye does, and what they were planned from.
        self._opaque_draws: "list[_Draw]" = []
        self._opaque_from: Any = None
        # What the passes were last given, by its name, each list beside what it held, and the draws
        # the index buffer holds the corners of.
        self._given: "dict[tuple[str, str], tuple[Any, Any]]" = {}
        self._taken: "_TakenByEveryDraw | None" = None
        self._corners_of: "list[_Draw] | None" = None
        # The passes drawing the solid parts of cut-out surfaces, and what of each draw they were made from.
        self._solid_parts: "tuple[list[dict[str, Any]], list[FramePass]]" = ([], [])

    def plan(
        self, gpu: Any, see_through: "list[Any]", view: Any, copies: "Mapping[int, CopiesOfAnObject]", most_turns: int
    ) -> None:
        """Plan the draws of the surfaces taken up, seen through `view`, as `DrawingTextures.view`
        hands it back, with the instanced objects' `copies` by the object, laid over them in up to
        `most_turns` turns with the cards of `see_through`, the drawing's."""
        surfaces = self._surfaces
        _clip_columns, eye, forward, _near, _far, _orthographic = view
        planned_from = (
            surfaces.drawn_otherwise,
            most_turns,
            frozenset(copies),
            (tuple(eye), tuple(forward)) if see_through else None,
        )
        if planned_from == self._planned_from:
            return
        # A camera that moves seldom changes what lies before what, and all else holds without that.
        order = see_through_farthest_first(see_through, view)
        ordered_from = (*planned_from[:3], order)
        if ordered_from == self._ordered_from:
            self._planned_from = planned_from
            return
        opaque_from = (surfaces.drawn_otherwise, frozenset(copies))
        if opaque_from != self._opaque_from:
            self._opaque_from, self._opaque_draws = opaque_from, self._with_kernels(self._opaque(copies))
        opaque = self._opaque_draws
        # A draw past those its kind's first kernel draws waits for another kernel, matte till then.
        ready = [surfaces.kernel_ready(gpu, draw.kind, draw.kernel) for draw in opaque]
        whole = [draw for draw, is_ready in zip(opaque, ready) if is_ready]
        waiting = [draw for draw, is_ready in zip(opaque, ready) if not is_ready]
        turns, laid_over = self._laid_over_in_turns(order, copies, most_turns)
        # Each asked, so every kernel still to be built is asked for at once.
        some_wait = not all([surfaces.kernel_ready(gpu, draw.kind, draw.kernel) for draw in laid_over])
        if some_wait:
            turns, laid_over = self._laid_over_in_turns(order, copies, most_turns, matte=True)
        self._cards_of_each_turn = [turn.color for turn in turns]
        planned = _those_held_where_alike(self._draws, [*whole, *_drawn_matte(waiting), *laid_over])
        if len(planned) != len(self._draws) or not all(map(is_, planned, self._draws)):
            self._draws = planned
        for draw in self._draws:
            if draw.drawn is None:
                draw.images = surfaces.images_of(draw)
        self.some_glass_hides_its_depth = any(
            draw.kind.draws_glass and any(map(hides_its_depth, draw.rows.values())) for draw in laid_over
        )
        self._planned_from, self._ordered_from = (None, None) if waiting or some_wait else (planned_from, ordered_from)

    def passes(
        self,
        gpu: Any,
        draw_arguments: "dict[str, Any]",
        targets: Any,
        extent: Any,
        constants: Any,
        bound_beside: "dict[str, Any]",
        eye: Any,
        copies: "Mapping[int, CopiesOfAnObject]",
        nearness_behind_the_glass: Any,
        cards_laid_over: CardsLaidOver,
    ) -> "list[FramePass]":
        """The draws `plan` planned, over `targets`' color at its depth, seen from `eye`: those of
        opaque surfaces, then those of the solid parts of cut-out ones, which hide what is behind them,
        then those laying see-through ones over what is behind them, each turn of
        them after the cards `cards_laid_over` draws in it."""
        taken = self._taken_by_every_draw(
            draw_arguments, targets, extent, constants, bound_beside, nearness_behind_the_glass
        )
        self._eye.data = struct.pack("<3f", *eye)
        if self._values_from != self._surfaces.values_changed:
            self._values_from, self._values_of_draws = self._surfaces.values_changed, {}
        planned_anew = self._corners_of is not self._draws
        if planned_anew:
            self._corners_of = None
            self._index_buffer_holding(gpu, [run for draw in self._draws for run in draw.corners])
            self._corners_of = self._draws
        first_index = 0
        opaque: "list[FramePass]" = []
        cut_out: "list[tuple[int | None, dict[str, Any]]]" = []
        laid_over = [[] if cards is None else cards_laid_over(cards) for cards in self._cards_of_each_turn]
        for draw in self._draws:
            made_with = (taken, self._surfaces.kernel(gpu, draw), self._index_buffer, first_index, self._values_from)
            drawn = draw.drawn
            if drawn is None or drawn.made_with != made_with:
                drawn = draw.drawn = self._drawn(draw, made_with)
            if draw.copied_before:
                laid_over[draw.turn].append(self._surfaces.behind_the_glass.copied(targets, extent))
            if draw.copies_of is not None:
                copied = copies[draw.copies_of]
                drawn.drawn_by.arguments["draw_counts"].counts = {
                    "instance_count": copied.copies, "first_instance": copied.first_instance
                }
            if drawn.solid_parts is not None:
                cut_out.append((draw.copies_of, drawn.solid_parts))
            (laid_over[draw.turn] if draw.kind.see_through else opaque).append(drawn.drawn_by)
            first_index += drawn.drawn_by.arguments["index_count"]
        if planned_anew:
            # Those of draws no longer planned are let go of.
            held_by = [draw.drawn.values_held_by for draw in self._draws if draw.drawn is not None]
            self._values_of_draws = {key: self._values_of_draws[key] for key in held_by if key is not None}
        made_from = [arguments for _, arguments in cut_out]
        if len(made_from) != len(self._solid_parts[0]) or not all(map(is_, made_from, self._solid_parts[0])):
            self._solid_parts = (made_from, self._surfaces.cut_outs.passes(cut_out, targets))
        return [*opaque, *self._solid_parts[1], *(drawn for turn in laid_over for drawn in turn)]

    def _taken_by_every_draw(
        self,
        draw_arguments: "dict[str, Any]",
        targets: Any,
        extent: Any,
        constants: Any,
        bound_beside: "dict[str, Any]",
        nearness_behind_the_glass: Any,
    ) -> _TakenByEveryDraw:
        """What every draw takes this frame: what it took the frame before where nothing of it changed,
        but for what a choice chooses, so that passes made with it hold."""
        kinds = {draw.kind for draw in self._draws}
        names = {HDR_COLOR, DEPTH_ATTACHMENT}
        if any(kind.see_through for kind in kinds):
            names |= {SHOWN_AS_IT_ARRIVES, VIDEO_LIGHT}
        glass = any(kind.draws_glass for kind in kinds)
        parts = {
            "bindings": {**draw_arguments["bindings"], **bound_beside},
            "behind the glass": (
                self._surfaces.behind_the_glass.bindings(targets, nearness_behind_the_glass) if glass else {}
            ),
            "arguments": {
                **{name: value for name, value in draw_arguments.items() if name != "bindings"},
                "extent": extent,
                "push_constants": constants,
            },
            "targets": {name: targets[name] for name in names},
        }
        alike = self._taken is not None and sum(map(len, parts.values())) == len(self._given)
        given: "dict[tuple[str, str], tuple[Any, Any]]" = {}
        for part, held in parts.items():
            for name, value in held.items():
                before = self._given.get((part, name))
                if before is None or not _is_the_same(before, value):
                    alike = False
                elif isinstance(value, Choice):
                    before[0].chosen = value.chosen
                    held[name] = value = before[0]
                given[part, name] = (value, _contents(value))
        if not alike or self._taken is None:
            self._given = given
            self._taken = _TakenByEveryDraw(*parts.values())
        return self._taken

    def _drawn(self, draw: _Draw, made_with: "tuple[Any, ...]") -> _Drawn:
        """The pass of `draw`, made with what every draw takes, its kernel, the index buffer and its
        first index there."""
        taken, kernel, index_buffer, first_index, _values_from = made_with
        # A scene has hundreds, and each one bound costs every draw binding it time.
        images = taken.bindings[IMAGES_BINDING]
        read = {at: images[at] for at in (range(len(images)) if draw.images is None else draw.images) if at < len(images)}
        bound = {**taken.bindings, IMAGES_BINDING: read, CLAMPED_IMAGES_BINDING: read}
        if draw.kind.draws_glass:
            bound.update(taken.behind_the_glass)
        declared = set(kernel.binding_names)
        bindings = {name: binding for name, binding in bound.items() if name in declared}
        held_by = None
        if not isinstance(draw.kind.shader, Matte):
            held_by = (draw.kind, draw.first_material, tuple((index, id(row)) for index, row in draw.rows.items()))
            if held_by not in self._values_of_draws:
                self._values_of_draws[held_by] = self._values(draw)
            bindings[PIXEL_UNIFORM_BUFFER] = self._values_of_draws[held_by]
        # A see-through surface hides as much of a card's video behind it as of the light.
        drawn_into = [HDR_COLOR, *((SHOWN_AS_IT_ARRIVES, VIDEO_LIGHT) if draw.kind.see_through else ())]
        color_targets = [taken.targets[name] for name in drawn_into]
        arguments = {
            **taken.arguments,
            "bindings": bindings,
            "index_buffer": index_buffer,
            "index_type": "uint32",
            "first_index": first_index,
            "index_count": sum(count for _, count in draw.corners),
            "color_targets": color_targets,
            "depth_target": taken.targets[DEPTH_ATTACHMENT],
            "keep": [*color_targets, taken.targets[DEPTH_ATTACHMENT]],
        }
        if draw.copies_of is not None:
            arguments["draw_counts"] = Counts({})
        cut_out = draw.kind.see_through and any(map(may_be_cut_out, draw.rows.values()))
        return _Drawn(
            made_with,
            FramePass("materialx", kernel, arguments),
            {**arguments, "bindings": bound} if cut_out else None,
            held_by,
        )

    def _values(self, draw: _Draw) -> "PerFrame | PerFrameAt":
        """The values of `draw`, seen from the eye of each frame where its shader reads it."""
        values = self._surfaces.values(draw)
        eye_at = where_the_eye_lies(self._surfaces.shader(draw.kind), draw.first_material, draw.rows)
        return PerFrameAt(values, self._eye, eye_at) if eye_at else PerFrame(values)

    def _index_buffer_holding(self, gpu: Any, corners: "list[tuple[int, int]]") -> Any:
        """The index buffer drawing each `(first corner, corner count)` of `corners` in order from
        its start: the one held, only what differs from what it holds written, since a scene has
        millions of corners, or, where they do not fit, one twice as large as they need, made once."""
        held, runs = self._index_buffer, joined_runs(corners)
        byte_size = sum(count for _, count in runs) * INDEX_BYTES
        if not runs:
            return held
        if held is None or held.byte_size < byte_size:
            held = gpu.create_geometry_buffer(indices_of(runs).ljust(2 * byte_size, b"\0"), ["index"])
            self._index_buffer = held
        else:
            at, changed = what_changed(self._corners_held, runs)
            if changed:
                # Not known until the write lands, so one that fails is written again.
                self._corners_held = []
                held.write(indices_of(changed), offset=at * INDEX_BYTES)
        self._corners_held = runs
        return held

    def _opaque(self, copies: "Mapping[int, CopiesOfAnObject]") -> "list[_Draw]":
        """The draws of the surfaces' opaque meshes, then of those of the objects of `copies`, as
        few of each kind as its slots allow."""
        surfaces = self._surfaces
        of_kind: "dict[SurfaceKind, list[dict[str, Any]]]" = {}
        for row in sorted(surfaces.rows, key=lambda row: row["index"]):
            if row["opaque"]:
                of_kind.setdefault(surfaces.kinds[row["index"], False], []).append(row)
        draws: "list[_Draw]" = []
        for kind, rows in of_kind.items():
            for row in rows:
                self._join(draws, _Draw(kind, row["index"]), row, row["opaque"])
        return [*draws, *self._copies_drawn(copies, False, lambda material: surfaces.kinds[material, False])]

    def _copies_drawn(
        self, copies: "Mapping[int, CopiesOfAnObject]", see_through: bool, kind_of: "Callable[[int], SurfaceKind]"
    ) -> "list[_Draw]":
        """The draws of the `see_through` or opaque meshes of each object of `copies`, as few of each
        kind, which `kind_of` tells by a material's index, as its slots allow."""
        corners_of: "dict[tuple[int, SurfaceKind], list[tuple[dict[str, Any], list[tuple[int, int]]]]]" = {}
        for row in sorted(self._surfaces.rows, key=lambda row: row["index"]):
            of_each: "dict[int, list[tuple[int, int]]]" = {}
            for object_, first, count, shows_through in row["copied"]:
                if shows_through == see_through and object_ in copies:
                    of_each.setdefault(object_, []).append((first, count))
            for object_, corners in of_each.items():
                corners_of.setdefault((object_, kind_of(row["index"])), []).append((row, corners))
        draws: "list[_Draw]" = []
        for (object_, kind), rows in corners_of.items():
            for row, corners in rows:
                self._join(draws, _Draw(kind, row["index"], copies_of=object_), row, corners)
        return draws

    def _laid_over_in_turns(
        self,
        order: "list[tuple[int, int]]",
        copies: "Mapping[int, CopiesOfAnObject]",
        most_turns: int,
        matte: bool = False,
    ) -> "tuple[list[LaidOverTurn], list[_Draw]]":
        """The turns laying each see-through mesh and card of `order`, farthest first, over what is
        behind it, and the draws of the surfaces among them, after those of the see-through copies
        of the objects of `copies`, each `matte` or as its kind says."""
        surfaces = self._surfaces
        kind_of = (lambda _material: SurfaceKind(Matte(), True)) if matte else (lambda material: surfaces.kinds[material, True])
        mesh_at = {
            int(first): (kind_of(row["index"]), row, int(first), int(count))
            for row in surfaces.rows
            for first, count, _middle in row["see_through"]
        }
        of_copies = self._copies_drawn(copies, True, kind_of)
        shows_the_scene = next((draw for draw in of_copies if draw.kind.draws_glass), None)
        if shows_the_scene is not None:
            shows_the_scene.copied_before = True
        turns = in_at_most(laid_over_in_turn(order, mesh_at.__contains__), most_turns)
        # Fewer layers of glass, then fewer turns, where the glass takes more copies than one frame
        # does; then the meshes of a kind together, where its draws are still too many.
        layers, by_kind = MOST_COPIES_BEHIND_THE_GLASS, False
        while _crowded(laid_over := [*of_copies, *self._laid_over(turns, mesh_at, layers, by_kind)]):
            if layers > 1:
                layers //= 2
            elif not by_kind:
                by_kind = True
            elif len(turns) > 1:
                turns = in_at_most(turns, len(turns) // 2)
            else:
                break
        return turns, self._with_kernels(laid_over)

    def _laid_over(
        self, turns: "list[LaidOverTurn]", mesh_at: "dict[int, Any]", layers: int, by_kind: bool
    ) -> "list[_Draw]":
        """The draws of the meshes of `turns` in order, each `(kind, row, first corner, corner
        count)` of `mesh_at` by its first corner, those of one kind together in each turn where
        `by_kind`; the glass among them parted into up to `layers` layers of as many meshes, each
        drawn after a copy that shows the ones behind it, and a layer begun with the first glass
        after the cards the color pass draws, which it shows too."""
        draws: "list[_Draw]" = []
        meshes = [(at, *mesh_at[first]) for at, turn in enumerate(turns) for first in turn.surfaces]
        if by_kind:
            met = {kind: place for place, kind in enumerate(dict.fromkeys(kind for _at, kind, *_mesh in meshes))}
            meshes.sort(key=lambda mesh: (mesh[0], met[mesh[1]]))
        glass = [kind.draws_glass for _at, kind, *_mesh in meshes]
        shown_in: "set[int]" = set()
        for (at, kind, row, first, count), lets_light_through, starts_a_layer in zip(meshes, glass, copies_before(glass, layers)):
            new_layer = lets_light_through and (starts_a_layer or at not in shown_in)
            if new_layer:
                shown_in.add(at)
            self._join(draws, _Draw(kind, row["index"], copied_before=new_layer, turn=at), row, [(first, count)])
        return draws

    def _join(
        self, draws: "list[_Draw]", draw: _Draw, row: "dict[str, Any]", corners: "list[tuple[int, int]]"
    ) -> None:
        """Add `corners` of `row` to the last of `draws` where they fit it: one of the same kind, turn
        and object as `draw`, whose slots reach from its first material to the row's; else to `draw`,
        added after it."""
        last = draws[-1] if draws else None
        fits = (
            last is not None
            and not draw.copied_before
            and (last.kind, last.turn, last.copies_of) == (draw.kind, draw.turn, draw.copies_of)
            and 0 <= row["index"] - last.first_material < self._surfaces.slots(draw.kind)
        )
        if last is None or not fits:
            draws.append(last := draw)
        last.rows[row["index"]] = row
        last.corners.extend((int(first), int(count)) for first, count in corners)

    @staticmethod
    def _with_kernels(draws: "list[_Draw]") -> "list[_Draw]":
        """`draws`, each with which of its kind's kernels it draws with."""
        drawn: "Counter[SurfaceKind]" = Counter()
        for draw in draws:
            draw.kernel = drawn[draw.kind] // DRAWS_OF_ONE_KERNEL_IN_A_BATCH
            drawn[draw.kind] += 1
        return draws


def _those_held_where_alike(held: "list[_Draw]", planned: "list[_Draw]") -> "list[_Draw]":
    """`planned`, each draw that one of `held` is alike in all it draws that one instead, with what it
    was drawn with: a camera that moves plans the see-through surfaces every frame, mostly the same."""

    def known_by(draw: _Draw) -> Any:
        return (
            draw.kind, draw.first_material, draw.copied_before, draw.turn, draw.copies_of, draw.kernel,
            tuple(draw.corners), tuple((index, id(row)) for index, row in draw.rows.items()),
        )  # fmt: skip

    planned_already = {id(draw) for draw in held}
    by_what_they_draw = {known_by(draw): draw for draw in held}
    return [
        draw if id(draw) in planned_already else by_what_they_draw.get(known_by(draw), draw) for draw in planned
    ]


def _contents(value: Any) -> "tuple[Any, ...] | None":
    """What `value` holds where it is a list or a choice, whose contents may change under it."""
    if isinstance(value, Choice):
        return value.candidates
    return tuple(value) if isinstance(value, (list, tuple)) else None


def _is_the_same(before: "tuple[Any, tuple[Any, ...] | None]", value: Any) -> bool:
    """Whether a pass given `value` is what one given what `before` holds is, beside the frame's own
    choice: a plain value by what it is, a list or a choice by what it holds, and all else by itself."""
    held, contents = before
    if contents is not None:
        now = _contents(value)
        return type(held) is type(value) and now is not None and len(now) == len(contents) and all(map(_alike, contents, now))
    return _alike(held, value)


def _alike(held: Any, value: Any) -> bool:
    return held is value or (type(held) is type(value) and isinstance(held, _KNOWN_BY_THEIR_VALUE) and held == value)


#: What a pass takes for what it is rather than as an object of the frame's.
_KNOWN_BY_THEIR_VALUE = (bytes, str, int, float, ExtentOf, HistoryView)


def _drawn_matte(draws: "list[_Draw]") -> "list[_Draw]":
    """The corners of `draws` in one matte draw of the scene itself, and one of each object's copies."""
    matte: "dict[int | None, _Draw]" = {}
    for draw in draws:
        joined = matte.setdefault(
            draw.copies_of, _Draw(SurfaceKind(Matte(), False), draw.first_material, copies_of=draw.copies_of)
        )
        joined.corners.extend(draw.corners)
    return list(matte.values())


def _kinds_of(row: "dict[str, Any]") -> "list[SurfaceKind]":
    """The kinds of shader the surface `row` draws through: one for its opaque meshes, one for its
    see-through ones."""
    shader = shader_of(row)
    copied = {shows_through for _object, _first, _count, shows_through in row["copied"]}
    return [
        SurfaceKind(shader, shows_through)
        for shows_through, drawn_once in ((False, row["opaque"]), (True, row["see_through"]))
        if drawn_once or shows_through in copied
    ]


def _crowded(draws: "list[_Draw]") -> bool:
    """Whether `draws`, laid over the opaque surfaces, are more of one kind than a frame takes, or
    copy the light behind the glass more often than it does."""
    drawn_of_each = Counter(draw.kind for draw in draws)
    return (
        max(drawn_of_each.values(), default=0) > MOST_LAID_OVER_DRAWS_OF_A_KIND
        or sum(draw.copied_before for draw in draws) > MOST_COPIES_BEHIND_THE_GLASS
    )


def _generate(kind: SurfaceKind) -> "tuple[GeneratedMaterialShader, float]":
    started = time.perf_counter()
    shader = generated_shader(kind)
    return shader, (time.perf_counter() - started) * 1000.0
