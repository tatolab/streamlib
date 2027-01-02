# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The draws of every surface a Scene Render draws, each through the shader MaterialX writes for it.

The surfaces of one kind (`SurfaceKind`) share a shader. Preview Surfaces' shaders hold the values of
many surfaces, each read by the material of the fragment drawn, so one draw draws many of them. A
pass after the color pass draws the opaque meshes of the surfaces of each kind over the black the
color pass left at their depth, then the see-through meshes, farthest first, in the places
`scene_render_laid_over` keeps for them, glass showing what is behind it bent and tinted. The color
pass draws the soft edges of its camera cards between them, each in its place from the farthest to
the nearest.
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
from .preview_surface_materialx import (
    fed_by_pictures,
    images_of,
    values_of_a_draw,
    where_the_eye_lies,
)
from .scene_render_color_pass_outputs import COLOR_PASS_OUTPUT_FORMATS
from .scene_render_cut_outs import CutOuts, may_be_cut_out
from .scene_render_dome_suns import SUNS_SPECULAR_BINDING
from .scene_render_far_sides import FarSidesOfTheGlass, shows_its_far_side
from .scene_render_frame_passes import (
    DEPTH_ATTACHMENT,
    HDR_COLOR,
    FramePass,
)
from .scene_render_frame_program import Choice, Counts, ExtentOf, HistoryView, PerFrame, PerFrameAt
from .scene_render_glass import MOST_COPIES_BEHIND_THE_GLASS, LightBehindTheGlass, hides_its_depth
from .scene_render_images import CLAMPED_IMAGES_BINDING, IMAGES_BINDING
from .scene_render_in_view import MeshesShown, RangesInView
from .scene_render_instances import DRAWS_OF_ONE_KERNEL_IN_A_BATCH, CopiesOfAnObject
from .scene_render_laid_over import MOST_PLACES, MeshLaidOver, Place, PlacesLaidOver, RangesLaidOver, copies_of, in_parts
from .scene_render_matte import MatteKernels
from .scene_render_own_shadows import OwnShadowsOfMaterials
from .scene_render_pass_names import names_of_materials, pass_drawing
from .scene_render_same_from_frame_to_frame import contents_of, is_the_same, with_images
from .scene_render_see_through import IndicesHeld, in_at_most, laid_over_in_turn, see_through_farthest_first
from .scene_render_shadows import SHADOW_ATLAS_BINDING
from .scene_render_soaked_light import SOAKED_LIGHT_OUTPUT_FORMATS, SOAKED_LIGHT_OUTPUTS, SoakedLight
from .scene_render_surface_shaders import (
    LAID_OVER_TARGETS,
    DocumentsAlike,
    MaterialXDocument,
    Matte,
    SurfaceKind,
    kinds_of,
    document_images,
    generated_in_ms,
    own_values_of_a_document,
    shader_of,
    surface_fragment,
    targets_of,
    values_of_a_surface,
    within_the_images,
)
from .scene_render_targets import COLOR_BLEND
from .scene_render_values_built_in import ValuesBuiltIn

#: Draws the camera cards the color pass lays over the opaque surfaces in one turn: what the index
#: buffer holds from a first index, so many.
CardsLaidOver = Callable[["tuple[int, int]"], "list[FramePass]"]


@dataclass(eq=False)
class _Draw:
    """One draw of surfaces of one kind: each surface by its material's index, the corners drawn in
    order, those `held` in the index buffer for it, its simpler meshes' after them, and the count of their
    indices, whether the light behind it is copied ahead of it, the instanced object it draws the copies of, where it does, and the place it is laid
    over in, for see-through surfaces of the scene itself, which says what it draws each frame."""

    kind: SurfaceKind
    rows: "dict[int, dict[str, Any]]" = field(default_factory=dict)
    corners: "list[tuple[int, int]]" = field(default_factory=list)
    held: "list[tuple[int, int]]" = field(default_factory=list)
    index_count: int = 0
    copied_before: bool = False
    copies_of: "int | None" = None
    place: "Place | None" = None
    #: The images its shader reads, its own surfaces' and the lights', or `None` for any of them.
    images: "list[int] | None" = None
    #: Which of its kind's kernels it draws with, one drawing only so often in a batch.
    kernel: int = 0
    #: Whether it is the first drawing the light that soaks into what it draws, over none.
    first_to_soak: bool = False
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
        far_sides: FarSidesOfTheGlass,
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
        self._alike = DocumentsAlike()
        self.behind_the_glass, self.far_sides, self.soaked_light = LightBehindTheGlass(), far_sides, SoakedLight()
        self.values_built_in = ValuesBuiltIn(
            bindings,
            self.shader,
            self._arguments_of_the_kernel,
            lambda kind, row: own_values_of_a_document(self._own_shader(kind, row), row),
        )
        # The drawing whose surfaces were last read and the live pictures its inputs were read with.
        self._rows_of: Any = None
        self._rows_with: "dict[tuple[str, str], int]" = {}
        # Each surface as the drawing holds it, and as the live pictures feed it.
        self._from_the_files: "list[dict[str, Any]]" = []
        self._from_the_pictures: "list[dict[str, Any]]" = []
        #: What each one's material is called, by its path.
        self.called: "dict[str, str]" = {}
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
        #: Whether opaque surfaces are to write how much of their light they mirror, now and when last taken up.
        self.tell_what_they_mirror = self._told_what_they_mirror = False
        #: Changes with the surfaces' values, and with what each draws through.
        self.values_changed = self.drawn_otherwise = 0
        # Each surface's kinds, by its row, and whether every one's kernel is ready or cannot be.
        self._kinds_of_rows: "dict[int, list[SurfaceKind]]" = {}
        self._settled = False

    def take_up(self, gpu: Any, textures: Any, pictures: "Mapping[tuple[str, str], int]" = {}) -> None:
        """Find what each surface of `textures` draws through this frame, asking for the shader and
        kernel of each kind met for the first time, each input `pictures` names by its material's
        path and its name fed by the image it holds, once the kernel reading it is ready."""
        self.values_built_in.begin_frame(self._settled, textures)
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
            self._kinds_of_rows = {**kinds_of(self._from_the_files), **kinds_of(self._from_the_pictures)}
            self.called = names_of_materials(row["path"] for row in self._from_the_files)
            self._settled = False
            self.values_changed += 1
        if self._told_what_they_mirror != self.tell_what_they_mirror:
            self._told_what_they_mirror, self._settled = self.tell_what_they_mirror, False
        if self._settled:
            return
        drawn_as = {kind: self._drawn_as(gpu, kind) for of_a_row in self._kinds_of_rows.values() for kind in of_a_row}
        rows, kinds, images_read = [], {}, {}
        for fed, own in zip(self._from_the_pictures, self._from_the_files):
            row = fed if fed is own or all(drawn_as[kind][0] for kind in self._kinds_of_rows[id(fed)]) else own
            rows.append(row)
            for kind in self._kinds_of_rows[id(row)]:
                material, (drawn, _) = row["index"], drawn_as[kind]
                if drawn is not None and self._reads_its_images(drawn, row, images_read):
                    kinds[material, kind.see_through] = self._alike.drawn_as(drawn)
                else:
                    kinds[material, kind.see_through] = SurfaceKind(Matte(), kind.see_through)
        waiting = [kind for kind, (_, stays) in drawn_as.items() if not stays]
        self._settled = not waiting
        if any(kind.see_through for kind in waiting):
            kinds.update({at: SurfaceKind(Matte(), True) for at in kinds if at[1]})
        if kinds != self.kinds or images_read != self.images_read or [id(row) for row in rows] != [id(row) for row in self.rows]:
            self.drawn_otherwise += 1
        self.rows, self.kinds, self.images_read = rows, kinds, images_read

    def placed_again(self, before: Any, now: Any) -> None:
        """`now`, drawn from now on, is the drawing `before` with some of its meshes, lights or cameras
        moved: every surface stays as it was read, and so do the passes drawing them."""
        if self._rows_of is before:
            self._rows_of, self.see_through = now, now.see_through

    def _drawn_as(self, gpu: Any, kind: SurfaceKind) -> "tuple[SurfaceKind | None, bool]":
        """What the surfaces of `kind` are drawn as this frame, telling what they mirror or not as asked
        for, but the other way while only the kernels for that are built, `None` while neither's are; and
        whether they stay drawn so."""
        kind, other = kind.telling(self._told_what_they_mirror), kind.telling(not self._told_what_they_mirror)
        if kind.tells_what_it_mirrors and kind in self._failed:
            kind, other = other, kind
        others = self.kernels_ready(self._alike.drawn_as(other)) if other != kind else 0
        if others and self.soaks(other) and not self._are_ready(gpu, other, self.soaked_light):
            others = 0
        if self._drawn_through(gpu, kind) and all([self.kernel_ready(gpu, kind, number) for number in range(1, others)]):
            return kind, True
        # One that cannot tell what it mirrors is asked for without from the next frame on.
        return other if others else None, kind in self._failed and not kind.tells_what_it_mirrors

    def _drawn_through(self, gpu: Any, kind: SurfaceKind) -> bool:
        """Whether the kernel of `kind`, the copy it reads where it shows what is behind it, and what
        spreads the light soaking into it, is ready, asking for each the first time."""
        copied = not kind.draws_glass or self._are_ready(gpu, kind, self.behind_the_glass, self.far_sides)
        return self.kernel_ready(gpu, kind) and copied and (not self.soaks(kind) or self._are_ready(gpu, kind, self.soaked_light))

    def soaks(self, kind: SurfaceKind) -> bool:
        """Whether light soaks into the surfaces of `kind`, whose shader is generated."""
        return not isinstance(kind.shader, Matte) and self.shader(kind).soaks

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
        return self._generated[kind.telling(False)].result()[0]

    def _own_shader(self, kind: SurfaceKind, row: "dict[str, Any]") -> GeneratedMaterialShader:
        """The shader the values of the surface `row`, drawn as `kind`, are laid out by: a document's own."""
        return self.shader(SurfaceKind(shader_of(row), kind.see_through) if "document" in row else kind)

    def slots(self, kind: SurfaceKind) -> "float":
        """How many materials, in a row by their index, one draw of `kind` draws the surfaces of."""
        if isinstance(kind.shader, Matte):
            return float("inf")
        return self.shader(kind).slots

    def values(self, draw: _Draw) -> bytes:
        """The values the shader of `draw` draws its surfaces with, the eye's position left out."""
        packed = {
            material: values_of_a_surface(
                draw.kind, self._own_shader(draw.kind, row), row, self.images_read.get(material, {})
            )
            for material, row in draw.rows.items()
        }
        return values_of_a_draw(self.shader(draw.kind), packed)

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
        one is, or its material's values built in."""
        kind = draw.kind
        if isinstance(kind.shader, Matte):
            return self.values_built_in.holding_every_part(self._matte.drawing(kind.see_through))
        built_in = self._requests[kind, draw.kernel].kernel()
        if not self._own_shadows.followed:
            return self.values_built_in.kernel(gpu, kind, draw.kernel, draw.rows, built_in)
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
        generating = self._generated.get(kind.telling(False))
        if generating is None:
            self._generated[kind.telling(False)] = self._generating.submit(generated_in_ms, kind.telling(False))
            return False
        if not generating.done():
            return False
        if generating.exception() is not None:
            self._fail(kind, generating.exception())
            return False
        drawn_as = self._alike.written(kind, generating.result()[0])
        if drawn_as != kind:
            ready = self.kernel_ready(gpu, drawn_as, number)
            if drawn_as in self._failed:
                self._fail(kind, f"it draws through the shader of {drawn_as.named}")
            return ready
        request = self._requests.get((kind, number))
        if request is None:
            shader, took_ms = generating.result()
            try:
                fragment = surface_fragment(kind, shader, self._bindings)
            except Exception as failure:
                self._fail(kind, failure)
                return False
            if number == 0:
                self._asked_at[kind] = time.perf_counter()
                log.info(f"Scene Render generated the MaterialX shader of {kind.named} in {took_ms:.0f} ms")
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

    def kernels_ready(self, kind: SurfaceKind) -> int:
        """How many kernels of `kind`, from its first, are built, asking for none."""
        if isinstance(kind.shader, Matte):
            return 1
        ready = 0
        while (request := self._requests.get((kind, ready))) is not None and request.state == "ready":
            ready += 1
        return ready

    def _are_ready(self, gpu: Any, kind: SurfaceKind, *drawn_beside: Any) -> bool:
        """Whether the kernels of each of `drawn_beside`, which the surfaces of `kind` are drawn with,
        are built."""
        try:
            return all([each.ready(gpu) for each in drawn_beside])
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
            "color_attachment_formats": [
                *COLOR_PASS_OUTPUT_FORMATS[: len(targets_of(kind))], *(SOAKED_LIGHT_OUTPUT_FORMATS if self.soaks(kind) else ())
            ],
            "label": f"materialx {kind.labeled}{f' {number + 1}' if number else ''}",
            **self._kernel_arguments,
            "samplers": samplers,
            **({"color_blend": COLOR_BLEND} if kind.see_through else {}),
        }

    def _fail(self, kind: SurfaceKind, failure: object) -> None:
        self._failed, self._settled = self._failed | {kind}, False
        self._warn_once(f"Scene Render draws {kind.named} {kind.drawn_instead}: {failure}")


@dataclass(eq=False)
class _SeeThrough:
    """What of a scene's see-through surfaces holds whatever the eye does: the draws of its instanced
    objects' copies, the groups the scene's own surfaces are drawn in, each a draw of no corners, and
    the group, corner count and whether it is glass of each mesh by its first corner, and those
    corners, as they are laid out."""

    of_copies: "list[_Draw]"
    groups: "list[_Draw]"
    mesh_at: "dict[int, tuple[int, bool, int]]"
    corners: "list[tuple[int, int]]"


class SurfacesSeen:
    """The draws of `surfaces` in one view, which hold while it, and they, stay as they are."""

    def __init__(self, surfaces: Surfaces, shows_far_sides: bool = True, as_they_are: bool = False) -> None:
        self._surfaces = surfaces
        # Whether its glass shows its far side, the corners of what may have one, farthest first, and its pass.
        self._shows_far_sides = shows_far_sides
        self._far_sides: "list[tuple[int, int]]" = []
        self._far_sides_drawn: "tuple[Any, FramePass] | None" = None
        # What every draw reads its corners from, each from where its own start.
        self._indices = IndicesHeld()
        # The ranges of it drawing the scene's see-through meshes, those of what else the view sees, and of what.
        self.ranges_laid_over = RangesLaidOver()
        self.ranges_in_view, self._runs_in_view = RangesInView(as_they_are=as_they_are), list[tuple[int, int]]()
        self._seen_of: "tuple[MeshesShown, Any] | None" = None
        # The draws whose corners hold whatever the eye does, then those of each place the scene's
        # see-through surfaces are laid over in, by the place.
        self._draws: "list[_Draw]" = []
        self._laid_over: "dict[int, _Draw]" = {}
        self._places = PlacesLaidOver()
        self._planned_from: Any = None
        self._ordered_from: Any = None
        # The cards the color pass draws in each turn of what is laid over the opaque surfaces.
        self._cards_of_each_turn: "list[tuple[int, int] | None]" = [None]
        #: How many of the passes last planned draw the opaque surfaces: the first of them.
        self.opaque_drawn = 0
        #: Whether some of the glass drawn is what the depth pass draws there.
        self.some_glass_hides_its_depth = False
        #: Whether each flag a pass names is on this frame.
        self.enabled: "dict[str, bool]" = {}
        # The values of each draw, by its kind and surfaces, packed once for the surfaces' values, and
        # the eye every one is seen from, written into them each frame.
        self._values_of_draws: "dict[Any, PerFrame | PerFrameAt]" = {}
        self._values_from = 0
        self._eye = PerFrame(b"")
        # The opaque draws and what is known of the see-through surfaces, and what each came from.
        self._opaque_draws: "list[_Draw]" = []
        self._see_through: "_SeeThrough | None" = None
        self._held_from: Any = None
        self._see_through_is_matte = False
        # What the passes were last given, by its name, each list beside what it held, and whether
        # the index buffer holds the corners planned.
        self._given: "dict[tuple[str, str], tuple[Any, Any]]" = {}
        self._taken: "_TakenByEveryDraw | None" = None
        self._corners_written = False
        # The passes copying the light behind the glass in each place for it, and what they were made with.
        self._copies: "tuple[_TakenByEveryDraw | None, dict[int, FramePass]]" = (None, {})
        # The passes drawing the solid parts of cut-out surfaces, what of each draw they were made
        # from, and those parts of the scene itself, beside what they were made with.
        self._solid_parts: "tuple[list[dict[str, Any]], list[FramePass]]" = ([], [])
        self._solid_scene: "tuple[Any, dict[str, Any]] | None" = None

    def plan(
        self,
        gpu: Any,
        see_through: "list[Any]",
        view: Any,
        copies: "Mapping[int, CopiesOfAnObject]",
        most_turns: int,
        meshes: MeshesShown,
    ) -> None:
        """Plan the draws of the surfaces taken up, seen through `view`, as `DrawingTextures.view`
        hands it back, with the instanced objects' `copies` by the object, laid over them in up to
        `most_turns` turns with the cards of `see_through`, the drawing's, whose `meshes` stand where
        the view may see them or not."""
        surfaces, self._seen_of = self._surfaces, (meshes, view)
        _clip_columns, eye, forward, _near, _far, _orthographic = view
        planned_from = (
            (surfaces.drawn_otherwise, meshes.vertex_of.changes),
            most_turns,
            frozenset(copies),
            (tuple(eye), tuple(forward)) if see_through else None,
        )
        if planned_from == self._planned_from:
            return
        # A camera that moves changes what lies before what, and all else holds without that.
        order = see_through_farthest_first(see_through, view)
        ordered_from = (*planned_from[:3], order)
        if ordered_from == self._ordered_from:
            self._planned_from = planned_from
            return
        held_from = (surfaces.drawn_otherwise, frozenset(copies))
        if held_from != self._held_from:
            self._held_from, self._see_through_is_matte = held_from, False
            self._opaque_draws = self._with_kernels(self._opaque(copies))
            self._see_through = self._what_is_see_through(copies)
        # A draw past those its kind's first kernel draws waits for another kernel, matte till then.
        ready = [surfaces.kernel_ready(gpu, draw.kind, draw.kernel) for draw in self._opaque_draws]
        whole = [draw for draw, is_ready in zip(self._opaque_draws, ready) if is_ready]
        waiting = [draw for draw, is_ready in zip(self._opaque_draws, ready) if not is_ready]
        assert self._see_through is not None
        if self._see_through_is_matte:
            # Until every kernel waited for is ready, asked for where it is not.
            its_own = self._what_is_see_through(copies)
            if all([surfaces.kernel_ready(gpu, draw.kind, draw.kernel) for draw in its_own.of_copies]):
                self._see_through, self._see_through_is_matte = its_own, False
        turns, all_ready, some_wait = self._lay_over(gpu, order, most_turns)
        if not all_ready:
            self._see_through, self._see_through_is_matte = self._what_is_see_through(copies, matte=True), True
            turns, _all_ready, some_wait = self._lay_over(gpu, order, most_turns)
        self._cards_of_each_turn = turns
        self._draws = [*whole, *_drawn_matte(waiting), *self._see_through.of_copies]
        soaking = [draw for draw in self._draws if surfaces.soaks(draw.kind)]
        for draw in self._draws:
            draw.first_to_soak = soaking[:1] == [draw]
            if draw.drawn is None:
                draw.images = surfaces.images_of(draw)
        self.some_glass_hides_its_depth = any(
            draw.kind.draws_glass and any(map(hides_its_depth, draw.rows.values()))
            for draw in (*self._see_through.of_copies, *self._see_through.groups)
        )
        self._corners_written = False
        still_to_come = waiting or some_wait or self._see_through_is_matte
        self._planned_from, self._ordered_from = (None, None) if still_to_come else (planned_from, ordered_from)

    def _what_is_see_through(self, copies: "Mapping[int, CopiesOfAnObject]", matte: bool = False) -> _SeeThrough:
        """What of the see-through surfaces, and of the see-through copies of the objects of `copies`,
        holds whatever the eye does, each `matte` or as its kind says."""
        surfaces = self._surfaces

        def kind_of(material: int) -> SurfaceKind:
            return SurfaceKind(Matte(), True) if matte else surfaces.kinds[material, True]

        of_copies = self._with_kernels(self._copies_drawn(copies, True, kind_of))
        shows_the_scene = next((draw for draw in of_copies if draw.kind.draws_glass), None)
        if shows_the_scene is not None:
            shows_the_scene.copied_before = True
        groups: "list[_Draw]" = []
        mesh_at: "dict[int, tuple[int, bool, int]]" = {}
        of_kind: "dict[SurfaceKind, int]" = {}
        for row in sorted(surfaces.rows, key=lambda row: row["index"]):
            if not row["see_through"]:
                continue
            kind = kind_of(row["index"])
            at = of_kind.get(kind)
            if at is None or len(groups[at].rows) >= surfaces.slots(kind):
                at = of_kind[kind] = len(groups)
                groups.append(_Draw(kind))
            groups[at].rows[row["index"]] = row
            for first, count, _middle in row["see_through"]:
                mesh_at[int(first)] = (at, kind.draws_glass, int(count))
        for group in groups:
            group.images = surfaces.images_of(group)
        return _SeeThrough(of_copies, groups, mesh_at, sorted((first, count) for first, (_, _, count) in mesh_at.items()))

    def _lay_over(
        self, gpu: Any, order: "list[tuple[int, int]]", most_turns: int
    ) -> "tuple[list[tuple[int, int] | None], bool, bool]":
        """Lay each see-through mesh and card of `order`, farthest first, over what is behind it.
        Answers the cards the color pass draws in each turn, whether every kernel it is drawn with is
        ready, and whether one that would keep the order closer is still to come."""
        see_through = self._see_through
        assert see_through is not None
        mesh_at, groups = see_through.mesh_at, see_through.groups
        # A double-sided mesh's faces turned away are laid out first, then those turned toward the eye.
        showing = {at for at, each in enumerate(groups) if self._shows_far_sides and shows_its_far_side(each)}
        self._far_sides = [
            (first, count // 6 * 3) for first, count in order if count >= 6 and mesh_at.get(first, (-1,))[0] in showing
        ]
        copies_for_objects = sum(draw.copied_before for draw in see_through.of_copies)
        turns = in_at_most(laid_over_in_turn(order, mesh_at.__contains__), most_turns)
        # Fewer layers of glass, then fewer turns, where they take more copies or places than a frame has.
        layers = MOST_COPIES_BEHIND_THE_GLASS
        while True:
            meshes = [
                MeshLaidOver(at, group, glass, (first, count))
                for at, turn in enumerate(turns)
                for first, (group, glass, count) in ((first, mesh_at[first]) for first in turn.surfaces)
            ]
            parts = in_parts(meshes, len(turns), layers)
            if (
                copies_of(parts) + copies_for_objects <= MOST_COPIES_BEHIND_THE_GLASS
                and sum(map(len, parts)) * len(groups) <= MOST_PLACES
            ):
                break
            if layers > 1:
                layers //= 2
            elif len(turns) > 1:
                turns = in_at_most(turns, len(turns) // 2)
            else:
                break
        drawn_of_copies = Counter(draw.kind for draw in see_through.of_copies)
        groups_of = Counter(group.kind for group in groups)

        def most_rounds(count: int) -> int:
            """The rounds of `count` parts there are places for, drawn with the kernels ready."""
            most = MOST_PLACES // max(count * len(groups), 1)
            for kind, of_the_kind in groups_of.items():
                draws = self._surfaces.kernels_ready(kind) * DRAWS_OF_ONE_KERNEL_IN_A_BATCH - drawn_of_copies[kind]
                most = min(most, draws // (count * of_the_kind))
            return most

        count, needed = self._places.take(parts, len(groups), most_rounds)
        self._laid_over = self._draws_of_the_places(groups, drawn_of_copies)
        # Asked for at once, for the rounds the order takes: a kernel draws only so many of them.
        could = max(min(needed, MOST_PLACES // max(count * len(groups), 1)), 1)
        some_wait = False
        for kind, of_the_kind in groups_of.items():
            if isinstance(kind.shader, Matte):
                continue
            kernels = -(-(drawn_of_copies[kind] + of_the_kind * count * could) // DRAWS_OF_ONE_KERNEL_IN_A_BATCH)
            some_wait |= not all([self._surfaces.kernel_ready(gpu, kind, number) for number in range(kernels)])
        drawn = [*see_through.of_copies, *self._laid_over.values()]
        all_ready = all([self._surfaces.kernel_ready(gpu, draw.kind, draw.kernel) for draw in drawn])
        return [turn.color for turn in turns], all_ready, some_wait

    def _draws_of_the_places(
        self, groups: "list[_Draw]", drawn_of_copies: "Counter[SurfaceKind]"
    ) -> "dict[int, _Draw]":
        """The draw of each place of surfaces, by the place: the one it had where its group is drawn
        as it was."""
        draws, drawn = {}, Counter(drawn_of_copies)
        for place in self._places.places:
            if place.group is None:
                continue
            group = groups[place.group]
            kernel = drawn[group.kind] // DRAWS_OF_ONE_KERNEL_IN_A_BATCH
            drawn[group.kind] += 1
            held = self._laid_over.get(id(place))
            if held is None or held.rows is not group.rows or (held.kind, held.kernel) != (group.kind, kernel):
                held = _Draw(group.kind, group.rows, place=place, images=group.images, kernel=kernel)
            draws[id(place)] = held
        return draws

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
        light_from_behind: "list[FramePass]" = [],
        jitter_phase: "int | None" = None,
    ) -> "list[FramePass]":
        """The draws `plan` planned, over `targets`' color at its depth, seen from `eye`: those of
        opaque surfaces, `light_from_behind` and what spreads the light soaked into them in the frame
        `jitter_phase` of the anti-aliasing's jitter, then those of
        the solid parts of cut-out ones, which hide what is behind them, then those laying see-through
        ones over what is behind them, each turn of them after the cards `cards_laid_over` draws in it.
        Each naming a flag runs where `enabled` holds it on."""
        taken = self._taken_by_every_draw(
            gpu, draw_arguments, targets, extent, constants, bound_beside, nearness_behind_the_glass
        )
        self._eye.data = struct.pack("<3f", *eye)
        if self._values_from != self._surfaces.values_changed:
            self._values_from, self._values_of_draws = self._surfaces.values_changed, {}
        planned_anew, places = not self._corners_written, self._places.places
        assert self._seen_of is not None and self._see_through is not None
        if planned_anew:
            for draw in self._draws:
                draw.held = draw.corners if draw.copies_of is not None else self._seen_of[0].pieces.with_the_simpler(draw.corners)
                draw.index_count = sum(count for _, count in draw.held)
            self._runs_in_view = [run for draw in self._draws for run in draw.held]
            self._indices.hold(gpu, [*self._runs_in_view, *self._see_through.corners], self._seen_of[0].vertex_of.vertices)
            first_index = sum(draw.index_count for draw in self._draws)
            self.ranges_laid_over.take_up(gpu, self._see_through.corners, first_index, places, self._far_sides)
            self._corners_written = True
        if self._draws:
            self.ranges_in_view.take_up(gpu, self._seen_of[0], self._runs_in_view, self._seen_of[1])
        first_index, soaks_in_view = 0, None
        opaque: "list[FramePass]" = []
        cut_out: "list[tuple[int | None, dict[str, Any]]]" = []
        laid_over = [[] if cards is None else cards_laid_over(cards) for cards in self._cards_of_each_turn]
        for draw in self._draws:
            drawn = self._drawn_with(gpu, draw, taken, first_index)
            if draw.copied_before:
                laid_over[0].append(self._surfaces.behind_the_glass.copied(targets, extent))
            if draw.copies_of is not None:
                copied = copies[draw.copies_of]
                drawn.drawn_by.arguments["draw_counts"].counts = {
                    "instance_count": copied.copies, "first_instance": copied.first_instance
                }
            if drawn.solid_parts is not None:
                cut_out.append((draw.copies_of, drawn.solid_parts))
            (laid_over[0] if draw.kind.see_through else opaque).append(drawn.drawn_by)
            if self._surfaces.soaks(draw.kind):
                soaks_in_view = soaks_in_view or self._is_in_view(draw, drawn)
            first_index += drawn.drawn_by.arguments["index_count"]
        self.enabled = {}
        if soaks_in_view is not None:
            self.enabled[SoakedLight.FLAG] = soaks_in_view
            opaque += light_from_behind + self._surfaces.soaked_light.passes(targets, extent, self._seen_of[1], jitter_phase)
        for number, place in enumerate(places):
            if place.flag is not None:
                self.enabled[place.flag] = place.used
            elif not place.used:
                continue
            if place.group is None:
                laid_over[place.turn].append(self._copy_in(number, place, taken, targets, extent))
                continue
            laid_over[place.turn].append(self._drawn_with(gpu, self._laid_over[id(place)], taken, 0).drawn_by)
        solid = self._solid_parts_of_the_scene(taken)
        if solid is not None:
            cut_out.append((None, solid))
        if planned_anew:
            # Those of draws no longer planned are let go of.
            every_draw = (*self._draws, *self._laid_over.values())
            held_by = {draw.drawn.values_held_by for draw in every_draw if draw.drawn is not None}
            self._values_of_draws = {key: values for key, values in self._values_of_draws.items() if key in held_by}
        made_from = [arguments for _, arguments in cut_out]
        if len(made_from) != len(self._solid_parts[0]) or not all(map(is_, made_from, self._solid_parts[0])):
            self._solid_parts = (made_from, self._surfaces.cut_outs.passes(cut_out, targets))
        far_sides = self._far_sides_in(taken)
        self.opaque_drawn = len(opaque)
        return [*opaque, *self._solid_parts[1], *far_sides, *(drawn for turn in laid_over for drawn in turn)]

    def _far_sides_in(self, taken: _TakenByEveryDraw) -> "list[FramePass]":
        """The pass drawing the far sides of the glass; none without any."""
        if not self._far_sides:
            return []
        in_order = self.ranges_laid_over.far_sides()
        made_with = (taken, self._indices.buffer, in_order, self._see_through)
        if self._far_sides_drawn is None or self._far_sides_drawn[0] != made_with:
            groups = self._see_through.groups if self._see_through is not None else []
            read = {at for group in groups if shows_its_far_side(group) for at in group.images or ()}
            bindings = with_images(taken.bindings, sorted(read))
            arguments = self._arguments(taken, bindings, in_order, LAID_OVER_TARGETS)
            self._far_sides_drawn = (made_with, self._surfaces.far_sides.drawn(arguments))
        return [self._far_sides_drawn[1]]

    def _is_in_view(self, draw: _Draw, drawn: _Drawn) -> bool:
        """Whether the view may see any of `draw`, which `drawn` draws."""
        arguments = drawn.drawn_by.arguments
        return draw.copies_of is not None or self.ranges_in_view.draws_and_indices(arguments["first_range"], arguments["range_count"])[0] > 0

    def _drawn_with(self, gpu: Any, draw: _Draw, taken: _TakenByEveryDraw, first_index: int) -> _Drawn:
        """The pass of `draw`: the one it had while it is drawn with the same."""
        indices = {"first_index": first_index, "index_count": draw.index_count}
        if draw.place is not None:
            indices = {"index_ranges": self.ranges_laid_over.buffer}
        elif draw.copies_of is None:
            # A copy stands elsewhere than its object's mesh, so what the view sees of that says nothing.
            indices.update(self.ranges_in_view.drawn_from(first_index, draw.index_count))
        made_with = (taken, self._surfaces.kernel(gpu, draw), self._indices.buffer, indices, self._values_from, draw.first_to_soak)
        if draw.drawn is None or draw.drawn.made_with != made_with:
            draw.drawn = self._drawn(draw, made_with)
        return draw.drawn

    def _copy_in(self, number: int, place: Place, taken: _TakenByEveryDraw, targets: Any, extent: Any) -> FramePass:
        """The pass copying the light behind the glass in `place`, the `number`th: the one it had while
        it copies the same."""
        if self._copies[0] is not taken:
            self._copies = (taken, {})
        held = self._copies[1].get(number)
        if held is None or held.enabled_by != place.flag:
            held = replace(self._surfaces.behind_the_glass.copied(targets, extent), enabled_by=place.flag)
            self._copies[1][number] = held
        return held

    def _solid_parts_of_the_scene(self, taken: _TakenByEveryDraw) -> "dict[str, Any] | None":
        """What draws the solid parts of the scene's own cut-out surfaces, among the corners of every
        see-through one, whose order hides nothing of one another's depth; `None` where it has none."""
        groups = self._see_through.groups if self._see_through is not None else []
        if not any(place.corners for place in self._places.places) or not any(may_be_cut_out(row) for group in groups for row in group.rows.values()):
            return None
        indices = self.ranges_laid_over.every_mesh
        made_with = (taken, self._indices.buffer, indices, self._see_through)
        if self._solid_scene is None or self._solid_scene[0] != made_with:
            images = [group.images for group in groups]
            read = None if any(each is None for each in images) else sorted({at for each in images for at in each or ()})
            bindings = with_images(taken.bindings, read)
            arguments = self._arguments(taken, bindings, indices, LAID_OVER_TARGETS)
            self._solid_scene = (made_with, arguments)
        return self._solid_scene[1]

    def _taken_by_every_draw(
        self,
        gpu: Any,
        draw_arguments: "dict[str, Any]",
        targets: Any,
        extent: Any,
        constants: Any,
        bound_beside: "dict[str, Any]",
        nearness_behind_the_glass: Any,
    ) -> _TakenByEveryDraw:
        """What every draw takes this frame: what it took the frame before where nothing of it changed,
        but for what a choice chooses, so that passes made with it hold."""
        kinds = {draw.kind for draw in (*self._draws, *self._laid_over.values())}
        names = {HDR_COLOR, DEPTH_ATTACHMENT, *(name for kind in kinds for name in targets_of(kind))}
        if any(map(self._surfaces.soaks, kinds)):
            names |= {*SOAKED_LIGHT_OUTPUTS}
        glass = any(kind.draws_glass for kind in kinds)
        parts = {
            "bindings": {**draw_arguments["bindings"], **bound_beside},
            "behind the glass": (
                {
                    **self._surfaces.behind_the_glass.bindings(targets, nearness_behind_the_glass),
                    **self._surfaces.far_sides.bindings(gpu, bool(self._far_sides)),
                }
                if glass
                else {}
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
                if before is None or not is_the_same(before, value):
                    alike = False
                elif isinstance(value, Choice):
                    before[0].chosen = value.chosen
                    held[name] = value = before[0]
                given[part, name] = (value, contents_of(value))
        if not alike or self._taken is None:
            self._given = given
            self._taken = _TakenByEveryDraw(*parts.values())
        return self._taken

    def _drawn(self, draw: _Draw, made_with: "tuple[Any, ...]") -> _Drawn:
        """The pass of `draw`, made with what every draw takes, its kernel, the index buffer and the indices of it."""
        taken, kernel, _index_buffer, indices, *_ = made_with
        bound = with_images(taken.bindings, draw.images)
        if draw.kind.draws_glass:
            bound.update(taken.behind_the_glass)
        declared = set(kernel.binding_names)
        bindings = {name: binding for name, binding in bound.items() if name in declared}
        held_by = None
        # An unlit material's kernel with its values built in reads no uniform at all.
        if PIXEL_UNIFORM_BUFFER in declared and not isinstance(draw.kind.shader, Matte):
            held_by = (draw.kind, tuple((index, id(row)) for index, row in draw.rows.items()))
            if held_by not in self._values_of_draws:
                self._values_of_draws[held_by] = self._values(draw)
            bindings[PIXEL_UNIFORM_BUFFER] = self._values_of_draws[held_by]
        left_in, soaks = self._surfaces.values_built_in.what_it_leaves_in(kernel), self._surfaces.soaks(draw.kind)
        arguments = self._arguments(taken, bindings, indices, (HDR_COLOR,) if left_in else targets_of(draw.kind), left_in)
        if soaks:
            beside = [taken.targets[name] for name in SOAKED_LIGHT_OUTPUTS]
            arguments["color_targets"] += beside
            arguments["keep"] += [] if draw.first_to_soak else beside
        if draw.copies_of is not None:
            arguments["draw_counts"] = Counts({})
        elif draw.place is not None:
            arguments["draw_counts"] = draw.place.counts
        cut_out = draw.place is None and draw.kind.see_through and any(map(may_be_cut_out, draw.rows.values()))
        flag = draw.place.flag if draw.place else SoakedLight.FLAG if soaks else None
        name = pass_drawing([self._surfaces.called[row["path"]] for row in draw.rows.values()])
        return _Drawn(
            made_with,
            FramePass(name, kernel, arguments, flag, tuple(row["path"] or "none" for row in draw.rows.values())),
            {**arguments, "bindings": bound} if cut_out else None,
            held_by,
        )

    def _arguments(
        self, taken: _TakenByEveryDraw, bindings: "dict[str, Any]", indices: "dict[str, Any]", drawn_into: "tuple[str, ...]",
        left_in: "tuple[Any, ...]" = (),
    ) -> "dict[str, Any]":
        """What a pass drawing `indices` of the index buffer, as a draw names them, into `drawn_into` is drawn
        with, binding `bindings`; and into `left_in`."""
        color_targets = [*(taken.targets[name] for name in drawn_into), *left_in]
        return {
            **{name: value for name, value in taken.arguments.items() if name != "shading_rates" or drawn_into != LAID_OVER_TARGETS},
            "bindings": bindings,
            "index_buffer": self._indices.buffer,
            "index_type": "uint32",
            **indices,
            "color_targets": color_targets,
            "depth_target": taken.targets[DEPTH_ATTACHMENT],
            "keep": [*color_targets, taken.targets[DEPTH_ATTACHMENT]],
        }

    def _values(self, draw: _Draw) -> "PerFrame | PerFrameAt":
        """The values of `draw`, seen from the eye of each frame where its shader reads it."""
        values = self._surfaces.values(draw)
        eye_at = where_the_eye_lies(self._surfaces.shader(draw.kind), len(draw.rows))
        return PerFrameAt(values, self._eye, eye_at) if eye_at else PerFrame(values)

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
                self._join(draws, _Draw(kind), row, row["opaque"])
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
                self._join(draws, _Draw(kind, copies_of=object_), row, corners)
        return draws

    def _join(
        self, draws: "list[_Draw]", draw: _Draw, row: "dict[str, Any]", corners: "list[tuple[int, int]]"
    ) -> None:
        """Add `corners` of `row` to the last of `draws` where they fit it: one of the same kind and
        object as `draw`, with a slot left for the row; else to `draw`, added after it."""
        last = draws[-1] if draws else None
        if (
            last is None
            or (last.kind, last.copies_of) != (draw.kind, draw.copies_of)
            or len(last.rows) >= self._surfaces.slots(draw.kind)
        ):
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


def _drawn_matte(draws: "list[_Draw]") -> "list[_Draw]":
    """The corners of `draws` in one matte draw of the scene itself, and one of each object's copies."""
    matte: "dict[int | None, _Draw]" = {}
    for draw in draws:
        joined = matte.setdefault(draw.copies_of, _Draw(SurfaceKind(Matte(), False), copies_of=draw.copies_of))
        joined.corners.extend(draw.corners)
    return list(matte.values())
