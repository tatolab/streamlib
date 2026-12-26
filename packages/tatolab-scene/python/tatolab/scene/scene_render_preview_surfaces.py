# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Preview Surfaces a Scene Render draws through MaterialX's own `UsdPreviewSurface`, and the
materials of glTF files through its `gltf_pbr`, each called a Preview Surface here.

Every Preview Surface whose textures feed the same inputs the same way shares one shader, which
holds the values of many surfaces, each read by the material of the fragment drawn. A pass after
the color pass draws the opaque meshes of the surfaces of each shader in one draw over the color
the color pass left at its depth, then the see-through meshes, farthest first, each run of them
of one shader in one draw laid over what is behind it, glass showing it bent and tinted. The color
pass draws its own see-through meshes and the soft edges of its camera cards between them, each in
its place from the farthest to the nearest. Until every surface's kernel is ready, and for good
where one cannot be made, the color pass shades them all, so no surface is drawn twice or not at
all.
"""

from __future__ import annotations

import time
from concurrent.futures import Future, ThreadPoolExecutor
from dataclasses import dataclass, field, replace
from typing import Any, Callable

from tatolab.sdk import log

from .materialx_shaders import PIXEL_UNIFORM_BUFFER, GeneratedMaterialShader, SceneRenderBindings, scene_render_fragment
from .preview_surface_materialx import (
    DOME_REFLECTION_OCCLUSION,
    DOME_SCATTER_OCCLUSION,
    OCCLUSION_DECLARATIONS,
    OCCLUSION_ENTRY_LINES,
    SurfaceShape,
    fed_by_pictures,
    generated_preview_surface_shader,
    image_of_each_texture,
    images_of,
    seen_from_the_eye,
    shape_of,
    values_of,
    values_of_a_draw,
)
from .scene_render_environment import SPECULAR_LEVELS
from .scene_render_frame_passes import DEPTH_ATTACHMENT, HDR_COLOR, HDR_COLOR_FORMAT, FramePass
from .scene_render_glass import (
    GLASS_SLANG,
    MOST_COPIES_BEHIND_THE_GLASS,
    LightBehindTheGlass,
    copies_before,
    hides_its_depth,
    showing_what_is_behind_it,
)
from .scene_render_occlusion import AMBIENT_OCCLUSION_READ_SLANG
from .scene_render_own_shadows import OwnShadowsOfMaterials
from .scene_render_color_pass_bindings import AMBIENT_OCCLUSION_BINDING_NUMBER
from .scene_render_shaders import SCENE_RENDER_SHARED_SLANG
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
from .scene_render_targets import COLOR_BLEND

#: The Slang a Preview Surface's fragment reads the ambient occlusion with.
_OCCLUSION_READ = (
    AMBIENT_OCCLUSION_READ_SLANG.replace("THE_AMBIENT_OCCLUSION_BINDING_NUMBER", str(AMBIENT_OCCLUSION_BINDING_NUMBER))
    + OCCLUSION_DECLARATIONS
)

#: The most times one batch draws one kernel, as the engine allows.
_MOST_DRAWS_OF_A_KERNEL = 8

#: Draws what the color pass lays over the opaque surfaces in one turn: what the index buffer holds
#: from a first index, so many, or `None` for none; and whether the turn is the first.
ColorLaidOver = Callable[["tuple[int, int] | None", bool], "list[FramePass]"]


@dataclass
class _Draw:
    """One draw of the surfaces of one shader: the kind of shader, the index of the first
    surface's material, each surface by its material's index, the corners drawn in order,
    whether the light behind it is copied ahead of it, and which turn of what is laid over the
    opaque surfaces it is of, for a see-through one."""

    kind: Any
    first_material: int
    rows: "dict[int, dict[str, Any]]" = field(default_factory=dict)
    corners: "list[tuple[int, int]]" = field(default_factory=list)
    copied_before: bool = False
    turn: int = 0


class PreviewSurfaces:
    """Each Preview Surface shape a Scene Render has met: its shaders generated once on
    `generating`, its kernels asked for once with `kernel_arguments`, and the draws of every surface
    of the drawing once every one is ready."""

    def __init__(
        self,
        kernel_arguments: "dict[str, Any]",
        bindings: SceneRenderBindings,
        generating: ThreadPoolExecutor,
        warn_once: "Callable[[str], None]",
        most_images: int,
        own_shadows: OwnShadowsOfMaterials,
    ) -> None:
        self._kernel_arguments = kernel_arguments
        self._bindings = bindings
        self._generating = generating
        self._warn_once = warn_once
        self._most_images = most_images
        self._own_shadows = own_shadows
        self._generated: "dict[Any, Future[tuple[GeneratedMaterialShader, float]]]" = {}
        self._requests: "dict[Any, Any]" = {}
        self._asked_at: "dict[Any, float]" = {}
        self._failed: "set[Any]" = set()
        self._behind_the_glass = LightBehindTheGlass()
        # The drawing whose surfaces were last read, and them.
        self._rows_of: Any = None
        # The live pictures its inputs were last read with.
        self._rows_with: "dict[tuple[str, str], int]" = {}
        self._rows: "list[dict[str, Any]]" = []
        self._some_hides_its_depth = False
        # The index buffer every draw reads its corners from, each from where its own start, and
        # the runs of corners it holds, none where they are not known.
        self._index_buffer: Any = None
        self._corners_held: "list[tuple[int, int]]" = []
        # This frame's draws, once `take_up` found every surface ready.
        self._draws: "list[_Draw]" = []
        # Each draw's values, by its shader and its surfaces, and the eye they are seen from,
        # while the drawing they were read from is drawn.
        self._values_of_draws: "dict[Any, tuple[Any, bytes]]" = {}
        # Every kind of shader the drawing's surfaces draw through, and the draws last planned for
        # them and where the eye stood for them.
        self._kinds: "list[Any]" = []
        self._planned_draws: "list[_Draw]" = []
        self._planned_from: Any = None
        # What the color pass draws in each turn of what is laid over the opaque surfaces.
        self._color_of_each_turn: "list[tuple[int, int] | None]" = [None]

    def rows(self, textures: Any, pictures: "dict[tuple[str, str], int]" = {}) -> "list[dict[str, Any]]":
        """`textures`' Preview Surfaces, as `DrawingTextures.preview_surface_materials` names
        them, each input `pictures` names by its material's path and its name fed by the image it
        holds, read once a drawing and again when `pictures` changes."""
        if self._rows_of is not textures or self._rows_with != pictures:
            self._rows_of, self._rows_with = textures, dict(pictures)
            self._rows = [
                fed_by_pictures(row, pictures, self._warn_once) if pictures else row
                for row in getattr(textures, "preview_surface_materials", [])
            ]
            self._values_of_draws = {}
            self._some_hides_its_depth = any(map(hides_its_depth, self._rows))
            self._kinds = list(dict.fromkeys(kind for row in self._rows for kind in _kinds_of(row)))
            self._planned_draws = []
        return self._rows

    @property
    def some_glass_hides_its_depth(self) -> bool:
        """Whether some of the glass drawn this frame is what the depth pass draws there."""
        return bool(self._draws) and self._some_hides_its_depth

    def take_up(
        self, gpu: Any, textures: Any, view: Any, most_turns: int, pictures: "dict[tuple[str, str], int]" = {}
    ) -> bool:
        """Whether this frame draws every Preview Surface of `textures` through MaterialX, as
        `_take_up` says, each input `pictures` names read from its live picture; read from its
        file or value while the kernels reading the pictures are not ready."""
        if self._take_up(gpu, textures, view, most_turns, pictures):
            return True
        return bool(pictures) and self._take_up(gpu, textures, view, most_turns, {})

    def _take_up(
        self, gpu: Any, textures: Any, view: Any, most_turns: int, pictures: "dict[tuple[str, str], int]"
    ) -> bool:
        """Whether this frame draws every Preview Surface of `textures` seen through `view`, as
        `DrawingTextures.view` hands it back, through MaterialX, which is so once every one's
        kernel is ready and its draws fit; asking for the generation and kernels of each shape met
        for the first time. The color pass lays its own see-through meshes and cards between them
        in up to `most_turns` turns."""
        self._draws = []
        rows = self.rows(textures, pictures)
        ready = bool(rows) and textures.environment_radiance is not None
        for row in rows if ready else []:
            if any(image >= self._most_images for image in images_of(row)):
                self._warn_once(
                    f"Scene Render draws its Preview Surfaces in its own shading: {row['path']} reads an "
                    f"image past the first {self._most_images}"
                )
                ready = False
        for kind in self._kinds if ready else []:
            copy_ready = not _draws_glass(kind) or self._the_copy_is_ready(gpu, kind)
            if self._ready_kernel(gpu, kind) is None or not copy_ready:
                ready = False
        if not ready:
            return False
        _clip_columns, eye, forward, _near, _far, _orthographic = view
        # The draws hold while the see-through meshes are seen from where they last were.
        seen_from = (most_turns, (tuple(eye), tuple(forward)) if any(row["see_through"] for row in rows) else None)
        if self._planned_from != seen_from or not self._planned_draws:
            self._planned_draws = self._planned(rows, textures.see_through, view, most_turns)
            self._planned_from = seen_from
        draws = self._planned_draws
        crowded = _crowded(draws)
        if crowded:
            self._warn_once(
                "Scene Render draws its Preview Surfaces in its own shading: those reading "
                f"{_named(crowded[0][0])} take more than {_MOST_DRAWS_OF_A_KERNEL} draws a frame"
            )
            return False
        self._draws = draws
        return True

    def passes(
        self,
        draw_arguments: "dict[str, Any]",
        targets: Any,
        extent: "tuple[int, int]",
        constants: Any,
        lit_by: "dict[str, Any]",
        eye: Any,
        gpu: Any,
        color_laid_over: ColorLaidOver,
    ) -> "tuple[list[FramePass], list[FramePass]]":
        """The draws `take_up` planned this frame, over `targets`' color at its depth, seen from
        `eye`: those of opaque surfaces, then those laying see-through ones over what is behind
        them, each turn of them after what `color_laid_over` draws in it; none where it found the
        surfaces not all ready."""
        if not self._draws:
            return [], []
        index_buffer = self._index_buffer_holding(gpu, [run for draw in self._draws for run in draw.corners])
        first_index = 0
        opaque: "list[FramePass]" = []
        laid_over: "list[list[FramePass]]" = [
            color_laid_over(color, turn == 0) for turn, color in enumerate(self._color_of_each_turn)
        ]
        for draw in self._draws:
            shader = self._generated[draw.kind].result()[0]
            kernel = self._kernel_drawn_with(gpu, draw.kind, shader)
            index_count = sum(count for _, count in draw.corners)
            # Each draw's values are packed once a drawing, and the eye's position written into
            # them again only when it moved.
            drawn_as = (draw.kind, draw.first_material, tuple(draw.rows))
            seen_from, values = self._values_of_draws.get(drawn_as, (None, b""))
            if seen_from is None:
                values = values_of_a_draw(
                    shader,
                    draw.first_material,
                    {material: self._values(shader, row) for material, row in draw.rows.items()},
                )
            if seen_from != tuple(eye):
                values = seen_from_the_eye(shader, values, draw.first_material, list(draw.rows), eye)
                self._values_of_draws[drawn_as] = (tuple(eye), values)
            bindings = {
                name: binding
                for name, binding in {
                    **draw_arguments["bindings"],
                    **lit_by,
                    **(self._behind_the_glass.bindings(targets, self.some_glass_hides_its_depth) if _draws_glass(draw.kind) else {}),
                }.items()
                if name in kernel.binding_names
            }
            bindings[PIXEL_UNIFORM_BUFFER] = values
            if draw.copied_before:
                laid_over[draw.turn].append(self._behind_the_glass.copied(targets, extent))
            (laid_over[draw.turn] if draw.kind[1] else opaque).append(
                FramePass(
                    "materialx",
                    kernel,
                    {
                        **draw_arguments,
                        "bindings": bindings,
                        "index_buffer": index_buffer,
                        "index_type": "uint32",
                        "first_index": first_index,
                        "index_count": index_count,
                        "color_targets": [targets[HDR_COLOR]],
                        "extent": extent,
                        "push_constants": constants,
                        "depth_target": targets[DEPTH_ATTACHMENT],
                        "keep": [targets[HDR_COLOR], targets[DEPTH_ATTACHMENT]],
                    },
                )
            )
            first_index += index_count
        return opaque, [drawn for turn in laid_over for drawn in turn]

    def _index_buffer_holding(self, gpu: Any, corners: "list[tuple[int, int]]") -> Any:
        """The index buffer drawing each `(first corner, corner count)` of `corners` in order from
        its start: the one held, only what differs from what it holds written, since a scene has
        millions of corners, or, where they do not fit, one twice as large as they need, made once."""
        held, runs = self._index_buffer, joined_runs(corners)
        byte_size = sum(count for _, count in runs) * INDEX_BYTES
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

    def _planned(
        self, rows: "list[dict[str, Any]]", see_through: "list[Any]", view: Any, most_turns: int
    ) -> "list[_Draw]":
        """The draws of `rows` seen through `view`: the opaque meshes of each shader's surfaces,
        as few draws as its slots allow, then every see-through mesh farthest from the eye first,
        each run of meshes one shader draws whose surfaces fit its slots in one draw, in up to
        `most_turns` turns with those of `see_through`, the drawing's, the color pass draws."""
        draws: "list[_Draw]" = []
        opaque: "dict[Any, list[dict[str, Any]]]" = {}
        for row in rows:
            if row["opaque"]:
                opaque.setdefault((shape_of(row), False), []).append(row)
        for kind, of_kind in opaque.items():
            for row in sorted(of_kind, key=lambda row: row["index"]):
                draw = self._joined(draws[-1] if draws else None, kind, row["index"])
                if draw is None:
                    draw = _Draw(kind, row["index"])
                    draws.append(draw)
                draw.rows[row["index"]] = row
                draw.corners.extend((int(first), int(count)) for first, count in row["opaque"])
        mesh_at = {int(first): (row, int(first), int(count)) for row in rows for first, count, _middle in row["see_through"]}
        turns = in_at_most(laid_over_in_turn(see_through_farthest_first(see_through, view), mesh_at.__contains__), most_turns)
        # Fewer layers, then fewer turns, where a shader's surfaces take more than one draw of one.
        layers = MOST_COPIES_BEHIND_THE_GLASS
        while _crowded(draws + (laid_over := self._laid_over(turns, mesh_at, layers))) and layers * len(turns) > 1:
            if layers > 1:
                layers //= 2
            else:
                turns = in_at_most(turns, len(turns) // 2)
        self._color_of_each_turn = [turn.color for turn in turns]
        return draws + laid_over

    def _laid_over(self, turns: "list[LaidOverTurn]", mesh_at: "dict[int, Any]", layers: int) -> "list[_Draw]":
        """The draws of the meshes of `turns` in order, each `(row, first corner, corner count)`
        of `mesh_at` by its first corner, the glass among them parted into up to `layers` layers
        of as many meshes, each drawn after a copy that shows the ones behind it, and a layer
        begun with the first glass after what the color pass draws, which it shows too."""
        draws: "list[_Draw]" = []
        meshes = [(at, *mesh_at[first]) for at, turn in enumerate(turns) for first in turn.preview_surfaces]
        glass = [_draws_glass((shape_of(row), True)) for _at, row, *_mesh in meshes]
        shown_in: "set[int]" = set()
        for (at, row, first, count), lets_light_through, starts_a_layer in zip(meshes, glass, copies_before(glass, layers)):
            new_layer = lets_light_through and (starts_a_layer or at not in shown_in)
            if new_layer:
                shown_in.add(at)
            kind = (shape_of(row), True)
            last = draws[-1] if draws and draws[-1].turn == at and not new_layer else None
            draw = self._joined(last, kind, row["index"])
            if draw is None:
                draw = _Draw(kind, row["index"], copied_before=new_layer, turn=at)
                draws.append(draw)
            draw.rows[row["index"]] = row
            draw.corners.append((first, count))
        return draws

    def _joined(self, draw: "_Draw | None", kind: Any, material: int) -> "_Draw | None":
        """`draw` where the surface of `material` drawn through `kind` joins it: one of the same
        shader whose slots reach from its first material to `material`."""
        if draw is None or draw.kind != kind:
            return None
        slots = self._generated[kind].result()[0].slots
        reach = [*draw.rows, material]
        if max(reach) - draw.first_material >= slots or min(reach) < draw.first_material:
            return None
        return draw

    def _values(self, shader: GeneratedMaterialShader, row: "dict[str, Any]") -> bytes:
        """One set of `shader`'s values: `row`'s, the eye's position left for `seen_from_the_eye`."""
        return shader.uniforms.packed(
            {
                **values_of(shader, row),
                "u_envLightIntensity": 1.0,
                "u_envRadianceMips": SPECULAR_LEVELS,
            }
        )

    def _ready_kernel(self, gpu: Any, kind: Any) -> Any:
        """The kernel of `kind` once it is ready; `None` meanwhile, and for good once generating
        or building it failed."""
        if kind in self._failed:
            return None
        if kind not in self._generated:
            self._generated[kind] = self._generating.submit(_generate, kind)
            return None
        generating = self._generated[kind]
        if not generating.done():
            return None
        if generating.exception() is not None:
            self._fail(kind, generating.exception())
            return None
        request = self._requests.get(kind)
        if request is None:
            shader, generated_in_ms = generating.result()
            try:
                fragment = preview_surface_fragment(shader, self._bindings, _draws_glass(kind))
            except Exception as failure:
                self._fail(kind, failure)
                return None
            shape, see_through = kind
            self._asked_at[kind] = time.perf_counter()
            self._requests[kind] = gpu.request_graphics_kernel(
                fragment_source=fragment, **self._arguments_of_the_kernel(kind)
            )
            log.info(
                f"Scene Render generated the MaterialX shader of a Preview Surface reading "
                f"{_named(shape)}{' laid over what is behind it' if see_through else ''} in {generated_in_ms:.0f} ms"
            )
            return None
        if request.state == "refused":
            self._fail(kind, request.refusal)
            return None
        if request.state != "ready":
            return None
        if kind in self._asked_at:
            log.info(
                f"Scene Render draws Preview Surfaces reading {_named(kind[0])} through their MaterialX "
                f"shader, its kernel ready {(time.perf_counter() - self._asked_at.pop(kind)) * 1000.0:.0f} ms after "
                "it was asked for"
            )
        return request.kernel()

    def _the_copy_is_ready(self, gpu: Any, kind: Any) -> bool:
        """Whether the kernel copying the light behind the glass of `kind` is built."""
        try:
            return self._behind_the_glass.ready(gpu)
        except RuntimeError as failure:
            self._fail(kind, failure)
            return False

    def _arguments_of_the_kernel(self, kind: Any) -> "dict[str, Any]":
        """What the kernel of `kind` is built with beside its fragment stage."""
        see_through = kind[1]
        return {
            "color_attachment_formats": [HDR_COLOR_FORMAT],
            "label": f"materialx preview surface{' see-through' if see_through else ''}",
            **self._kernel_arguments,
            **({"color_blend": COLOR_BLEND} if see_through else {}),
        }

    def _kernel_drawn_with(self, gpu: Any, kind: Any, shader: GeneratedMaterialShader) -> Any:
        """The kernel of `kind`, whose own is ready, with the project's own shadows once that
        one is."""
        arguments = self._arguments_of_the_kernel(kind)
        return self._own_shadows.kernel(
            gpu,
            kind,
            self._requests[kind].kernel(),
            lambda shadow_read: preview_surface_fragment(
                shader, replace(self._bindings, shadow_read=shadow_read), _draws_glass(kind)
            ),
            {**arguments, "label": f"{arguments['label']} with the project's shadows"},
        )

    def _fail(self, kind: Any, failure: object) -> None:
        self._failed.add(kind)
        self._warn_once(f"Scene Render draws its Preview Surfaces in its own shading: {failure}")


def preview_surface_fragment(
    shader: GeneratedMaterialShader, bindings: SceneRenderBindings, glass: bool = False
) -> str:
    """The Scene Render fragment stage of a Preview Surface's `shader`, bound as `bindings` says,
    reading the ambient occlusion and each texture by the material of the fragment drawn, and
    showing what is behind it bent and tinted where it is `glass`."""
    fragment = scene_render_fragment(
        shader,
        image_of_each_texture(shader),
        SCENE_RENDER_SHARED_SLANG,
        bindings,
        None,
        _OCCLUSION_READ + (GLASS_SLANG if glass else ""),
        OCCLUSION_ENTRY_LINES,
        DOME_REFLECTION_OCCLUSION,
        DOME_SCATTER_OCCLUSION,
    )
    return showing_what_is_behind_it(fragment) if glass else fragment


def _draws_glass(kind: Any) -> bool:
    """Whether the surfaces of `kind` show what is behind them as glass."""
    shape, see_through = kind
    return see_through and shape.glass


def _kinds_of(row: "dict[str, Any]") -> "list[Any]":
    """The kinds of shader `row`'s meshes draw through: its opaque meshes', then its see-through
    meshes'."""
    shape = shape_of(row)
    return [kind for kind, has in (((shape, False), row["opaque"]), ((shape, True), row["see_through"])) if has]


def _crowded(draws: "list[_Draw]") -> "list[Any]":
    """The kinds of shader `draws` draw through more often than one batch draws one kernel, that
    copying the light behind the glass by the kind of the first draw it is copied for."""
    drawn_of_each: "dict[Any, int]" = {}
    for draw in draws:
        drawn_of_each[draw.kind] = drawn_of_each.get(draw.kind, 0) + 1
    copied_for = [draw.kind for draw in draws if draw.copied_before]
    return [
        *(kind for kind, count in drawn_of_each.items() if count > _MOST_DRAWS_OF_A_KERNEL),
        *(copied_for[:1] if len(copied_for) > MOST_COPIES_BEHIND_THE_GLASS else []),
    ]


def _generate(kind: Any) -> "tuple[GeneratedMaterialShader, float]":
    started = time.perf_counter()
    shape, see_through = kind
    shader = generated_preview_surface_shader(shape.textures, see_through, shape.model)
    return shader, (time.perf_counter() - started) * 1000.0


def _named(shape: SurfaceShape) -> str:
    """The textured inputs of `shape` in words, and the surface node they feed."""
    read = ", ".join(name for name, _channel, _srgb in shape.textures)
    return f"{f'{read} from textures' if read else 'no texture'} ({shape.model})"
