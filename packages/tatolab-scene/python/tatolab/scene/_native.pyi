# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The native half of `tatolab-scene`, as the wheel's Python sees it.

Hand-written and gated against the compiled module by stubtest. The engine
never calls anything here.
"""

from collections.abc import Buffer, Sequence
from os import PathLike
from typing import Any, ClassVar, final

from .scene_state import AddedCamera, AddedLight, MaterialState

# pyo3 builds this from what the module registers, so the stub carries it too.
__all__ = [
    "BLEND_SHAPE_WEIGHT_NAMESPACE",
    "JOINT_POSE_NAMESPACE",
    "DrawingTextures",
    "SceneStage",
    "boxes_laid_out",
    "compressed_images",
    "default_prim_of",
    "editable_material_inputs",
    "first_visible_camera",
    "gain_of_the_sound_at",
    "gltf_animation_length",
    "mesh_spheres",
    "meshes_laid_out",
    "meshes_tiles_see",
    "mixed_sounds",
    "shares_of_the_brightest",
    "sound_samples",
    "sounds_of",
    "steps_simpler_in_tiles",
    "time_and_length_units",
]

#: The namespace of the attribute a blend shape's weight is read from and a wire drives:
#: `blendShape:jawOpen`.
BLEND_SHAPE_WEIGHT_NAMESPACE: str
#: The namespace of the attribute of a skeleton that poses one of its joints, and a wire drives:
#: `joint:Armature:Hips` for the joint `Armature/Hips`.
JOINT_POSE_NAMESPACE: str

def editable_material_inputs() -> list[tuple[str, int]]:
    """Each Preview Surface input a Scene reports and edits on a prim bound to the material, as
    `(name, how many numbers its value is)`."""

@final
class SceneStage:
    """One Scene node's stage, opened from a scene file under its override layer."""

    def __new__(
        cls,
        source: str | PathLike[str],
        overrides_usda: str,
        scratch_folder: str | PathLike[str],
    ) -> SceneStage:
        """Open the scene file at `source` under the override layer `overrides_usda`, writing what the
        stage reads from into `scratch_folder`. Raises `ValueError` saying why a file cannot open."""

    def prims(self) -> list[tuple[str, str]]:
        """Every prim the stage defines as `(path, type_name)`, parents before their children; a
        prim that only an `over` names is left out."""

    def overridden_prims_the_scene_lacks(self) -> list[str]:
        """The paths of the topmost prims the override layer edits that the stage does not
        define, in the stage's order."""

    def world_transform_at(self, prim_path: str, time_code: float) -> list[float]:
        """The transform the prim at `prim_path` composes to through its parents at
        `time_code`, each transform operation resolved from its time samples there, as a
        Transform's sixteen numbers row by row."""
    def transform_time_span_of(self, prim_path: str) -> tuple[float, float] | None:
        """The first and last time code the prim at `prim_path`'s transform holds a time
        sample at, through its own transform operations and its parents', or `None` where it
        is not time-sampled."""
    def own_transform_sample_times_of(self, prim_path: str) -> list[float]:
        """Each time code the prim at `prim_path`'s own transform, not its parents', holds a time
        sample at, in order; empty where it is not time-sampled."""
    def animation_span(self) -> tuple[float, float] | None:
        """When the scene file's own animation starts and ends, in seconds on its time line, or
        `None` for a file that animates nothing a renderer draws."""
    def play(
        self,
        under: str,
        but_not_under: list[str],
        driven: "Sequence[tuple[str, str]]",
        seconds: float,
    ) -> None:
        """Set each attribute the animation under the prim `under` moves to its value at
        `seconds` on its file's time line, but not those of prims under `but_not_under` or in
        `driven`, each `(prim, attribute)`, which a wire drives. `/` plays the scene file's
        own."""
    def attributes_played_under(self, under: str) -> list[tuple[str, str]]:
        """Each `(prim, attribute)` the animation played under the prim `under` moves; empty
        while none is."""
    def stop_playing(self) -> None:
        """Stop playing every animation, so what each moves composes from its file again."""
    def pose_of(
        self, prim_path: str
    ) -> (
        tuple[tuple[float, float, float], tuple[float, float, float], tuple[float, float, float]]
        | None
    ):
        """The prim at `prim_path`'s own transform as `(translate, rotate, scale)`, the rotation in
        degrees about X, then Y, then Z, or `None` for a prim with no transform of its own."""

    def blend_shape_weights_of(self, prim_path: str) -> list[tuple[str, float]]:
        """The blend shape weights the prim at `prim_path` holds, as `(name, weight)`: a glTF
        node's targets', an animation's, or one a wire drives on it."""

    def joint_poses_of(self, prim_path: str) -> list[tuple[str, tuple[float, ...]]]:
        """The transform each joint of the skeleton at `prim_path` is posed by relative to its
        parent, as `(attribute, numbers)`: the `joint:` attribute a wire poses it through, and
        the 16 numbers of its transform row by row, multiplying a column."""

    def bound_surface_of(self, prim_path: str) -> str | None:
        """The path of the Preview Surface shader the prim at `prim_path` is bound to, whose
        `inputs:` attributes its material inputs are, or `None` for a prim bound to none."""

    def pivot_and_axes_of(
        self, prim_path: str
    ) -> (
        tuple[
            tuple[float, float, float],
            tuple[tuple[float, float, float], tuple[float, float, float], tuple[float, float, float]],
        ]
        | None
    ):
        """Where the prim at `prim_path` has its own origin in the stage's space, and where its
        own X, Y and Z go there, each as long as its transform scales it, as `(pivot, (x, y, z))`;
        `None` for a prim with no transform of its own or one the stage does not define. Raises
        `ValueError` saying why the stage cannot read the prim's transform."""

    def own_box_of(
        self, prim_path: str
    ) -> tuple[tuple[float, float, float], tuple[float, float, float]] | None:
        """The box the meshes at and under the prim at `prim_path` fill at rest, in that prim's own
        space before its transform sizes and places it, as `(lowest, highest)`, or `None` where it
        draws none. Meshes inside an instance, and those not drawn, are left out. Raises
        `ValueError` for a prim the stage does not define."""

    def own_triangles_of(self, prim_path: str) -> bytes:
        """The corners of the triangles of the meshes `own_box_of` measures, in the same space, as
        little-endian 32-bit floats: three numbers for each corner and three corners for each.
        Raises `ValueError` for a prim the stage does not define."""

    def set_pose(
        self,
        prim_path: str,
        translate: tuple[float, float, float] | None = None,
        rotate: tuple[float, float, float] | None = None,
        scale: tuple[float, float, float] | None = None,
    ) -> None:
        """Author the parts of the prim at `prim_path`'s pose given, in the override layer, keeping
        the others. Raises `ValueError` for a prim the stage does not hold or one with no
        transform of its own."""

    def material_inputs_of(
        self, prim_path: str
    ) -> list[tuple[str, float | tuple[float, float, float] | None, str | None]] | None:
        """The Preview Surface inputs a person edits of the material the prim at `prim_path` is
        bound to, as `(name, value, texture)`: a number or `(r, g, b)` with no texture, or no
        value and the file of the texture that feeds it. `None` for a prim bound to no Preview
        Surface."""

    def materialx_source_of(self, material_path: str) -> "tuple[str, str | None] | None":
        """The MaterialX document the material prim at `material_path` draws through, as
        `(document, material name or None)`, or `None` for a prim that names none."""

    def bound_material_of(self, prim_path: str) -> str | None:
        """The path of the material the prim at `prim_path` is drawn with, or `None` for a prim
        bound to none the stage holds."""

    def given_materialx_values_of(self, material_path: str) -> "list[tuple[str, list[float]]]":
        """Each value the material prim at `material_path` gives an input of its document, as
        `(input, numbers)`, the input named by its node and its own name with `:` between them;
        one number alone goes to every component of the input."""

    def give_a_materialx_value(self, material_path: str, input: str, numbers: "Sequence[float]") -> None:
        """Give `input` of the document the material prim at `material_path` draws through the
        value `numbers`, one to four of them, in the override layer. Raises `ValueError` for a
        prim that draws through no document."""

    def set_material_input(
        self, prim_path: str, input: str, value: float | tuple[float, float, float]
    ) -> None:
        """Author the material input `input` of the Preview Surface the prim at `prim_path` is
        bound to as `value`, a number or `(r, g, b)`, in the override layer. Raises `ValueError`
        for an input that is not edited, a value of the wrong shape, a prim bound to no Preview
        Surface, or an input a texture feeds."""

    def drive(self, prim_path: str, attribute: str, value: float | Sequence[float]) -> None:
        """Drive the prim at `prim_path`'s `attribute` to `value` in the wired layer, which is never
        saved: a number, or a transform's 16 numbers, row by row, which drive a `matrix4d`.
        Raises `ValueError` for a prim the stage does not hold or an attribute of a type the
        value does not drive."""

    def stop_driving(self, prim_path: str, attribute: str) -> None:
        """Stop driving the prim at `prim_path`'s `attribute`, so it takes its own value again."""

    def driven_value_of(
        self, prim_path: str, attribute: str
    ) -> float | tuple[float, ...] | list[float] | None:
        """The composed value of the prim at `prim_path`'s `attribute` as a wire drives it: a
        number, a tuple for an attribute of several components, a matrix as the transform's 16
        numbers that drive it, or `None`."""

    def overrides_usda(self) -> str:
        """The override layer, every edit made to the stage, as USDA text."""

    def replace_overrides(self, overrides_usda: str) -> None:
        """Replace the override layer with `overrides_usda` without reading the scene file again.
        Raises `ValueError` for a broken layer, and the stage keeps the one it had."""

    def move_by_overrides(self, overrides_usda: str) -> bool:
        """Replace the override layer with `overrides_usda` where all it changes is where prims stand,
        placing those without the stage taking it in until something else of the stage is read.
        Hands back whether it did; where not, nothing changed and `replace_overrides` takes it up."""

    def prims_alone_moved_by_overrides(self, overrides_usda: str) -> list[tuple[str, str]] | None:
        """Each `(prim, attribute)` that places a prim `overrides_usda` has otherwise than the
        override layer the stage holds, where that is all it changes of the stage. `None` where it
        changes anything else, moves a prim the stage does not define, one an animation moves or one
        that other prims compose too, or is a broken layer."""

    def is_composed_by_others(self, prim_path: str) -> bool:
        """Whether the prim at `prim_path` is at or under one others compose, by an internal reference
        or an inherit, so a move of it moves them too. Raises `ValueError` for a prim the stage does
        not define."""

    def replace_added(
        self, objects: "list[tuple[str, str, tuple[float, ...] | None, bool | None, str | None, bool, str | None]]"
    ) -> list[str]:
        """Replace the objects nodes down the scene wire added with `objects`, each `(name, shape
        file, placement as a `Transform`'s 16 numbers or `None`, visible, part or `None`,
        instanced, material path or `None`)`, an instanced one drawn as copies in draws of their own,
        and one with a material drawn with it in place of its own: each
        with no part a prim under `/Added` referencing its file, at the origin with no
        placement, and each naming a part the object already in the scene it drives instead,
        stronger than an edit, its placement kept with none. Raises `ValueError` for a shape
        that does not open, or a part the scene defines no prim at or that an added object is.
        Hands back the path of the prim of each object with no part, in order."""

    def replace_added_lights(self, lights: "Sequence[AddedLight]") -> list[str]:
        """Replace the lights Light nodes down the scene wire added with `lights`, each a prim
        under `/AddedLights`. Raises `ValueError` for a kind that is not a light's or a number
        that is not finite, and the stage keeps the lights it had. Hands back the path of each
        light's prim, in order."""

    def replace_added_cameras(self, cameras: "Sequence[AddedCamera]") -> list[str]:
        """Replace the cameras Scene Camera nodes down the scene wire added with `cameras`, each a
        prim under `/AddedCameras`. Raises `ValueError` for a number that is not finite or a field
        of view past 180 degrees, and the stage keeps the cameras it had. Hands back the path of
        each camera's prim, in order."""

    def replace_added_materials(self, materials: "Sequence[MaterialState]") -> list[str]:
        """Replace the materials Material nodes down the scene wire handed on with `materials`,
        each a prim under `/AddedMaterials`. Raises `ValueError` for a file that is not there or
        does not read, or a value no input takes, and the stage keeps the ones it had. Hands back
        the path of each one's prim, in order."""

    def drawing_textures(self, told_apart: list[str] = ...) -> DrawingTextures:
        """What a renderer draws of the stage, laid out as Scene Render's shaders read it, the
        materials drawn alike as one but those at the paths `told_apart`. Raises `ValueError` for a
        scene with more to draw than a Scene Render draws."""
    def drawing_textures_with_moved_prims(
        self, earlier: DrawingTextures, driven: list[tuple[str, str]]
    ) -> DrawingTextures | None:
        """`earlier`, this stage's last drawing, with each mesh, light and camera at or under a prim
        whose transform operation `driven` names, as `(prim, attribute)`, placed where it stands
        now, each mesh posed by the joints, skeleton animations and blend shapes it names, and each
        light it changes shining as it does now, without laying the stage out again. `None` where one of those attributes
        does something else, or one of those prims holds something else a drawing reads or a mesh a
        move does not place alone, which only `drawing_textures` draws."""

@final
class DrawingTextures:
    """A stage's drawing as the vertices and textures the Scene Render node's shaders read: the
    vertices, the records and the images."""

    DATA_TEXTURE_WIDTH: ClassVar[int]
    """How many texels wide the records texture is."""
    FLOATS_PER_CORNER: ClassVar[int]
    """How many floats a corner takes in the vertices."""
    TEXELS_PER_MESH: ClassVar[int]
    GRID_KIND_BACKGROUND: ClassVar[int]
    """The kind a mesh record names for a camera background, spread over the picture behind
    everything."""
    GRID_KIND_OCCLUDER: ClassVar[int]
    """The kind a mesh record names for a head occluder, which hides what is behind it."""
    GRID_KIND_FACE: ClassVar[int]
    """The kind a mesh record names for the grid of a live face, which the vertex stage lays
    over the face points wired into Scene Render and which hides what is behind it."""
    FACE_GRID_CELLS: ClassVar[int]
    """How many cells a face's grid has along each side."""
    TEXELS_PER_MATERIAL_INPUT: ClassVar[int]
    READ_AT_THE_FIRST_SET: ClassVar[float]
    READ_AT_THE_SECOND_SET: ClassVar[float]
    TEXELS_PER_MATERIAL: ClassVar[int]
    TEXELS_PER_LIGHT: ClassVar[int]
    TEXELS_PER_BLEND_SHAPE_POINT: ClassVar[int]
    TEXELS_PER_SKINNED_POINT: ClassVar[int]
    TEXELS_PER_JOINT: ClassVar[int]
    #: The most triangles a Scene Render draws.
    MOST_TRIANGLES: ClassVar[int]
    #: The most images the shaders read: the length of the array of textures they declare.
    MOST_IMAGES: ClassVar[int]

    @property
    def vertices(self) -> bytes:
        """Every corner's `FLOATS_PER_CORNER` little-endian floats, corner by corner, as the
        vertex buffer holds them."""
    @property
    def card_paths(self) -> list[str]:
        """The prim path of every camera card, in the order the drawing numbers them from 1."""
    @property
    def corner_count(self) -> int:
        """How many corners there are to draw, three to a triangle."""
    @property
    def card_shadow_casters(self) -> tuple[int, int]:
        """The corners of every card shadow's caster, laid out together, as `(first_corner,
        corner_count)`: `(0, 0)` where no card casts a shadow."""
    @property
    def instanced(self) -> list[tuple[str, int, int]]:
        """Each object drawn as many copies, as `(prim path, first_corner, corner_count)`, its
        meshes' corners laid out together, in the order `replace_added` named them."""
    @property
    def instanced_boxes(self) -> list[tuple[tuple[float, float, float], tuple[float, float, float]] | None]:
        """The box each of `instanced` fills, as `bounds` gives one, or `None` for one of no corners."""
    @property
    def glowing_parts(self) -> bytes:
        """Each part of a mesh that glows with one color, where it stands, as 16 little-endian
        floats: its middle and the index of the instanced object it is of, or -1; `F` and `Q`'s zz;
        its xx, xy, xz and yy; the light it sends and `Q`'s yz. Seen from the unit direction `v` its
        front faces cover `(sqrt(v Q v) + v . F) / 2` of area."""
    @property
    def meshes_shown(self) -> "list[bytes]":
        """Each mesh laid out, in order, as four arrays: its first corner, a `uint32`; whether a
        draw of the scene shows it in its box alone, 0, anywhere, 1, or nowhere, 2, a byte; the
        box's middle and half its widths, six `float64`; and the number of the pose its skin and
        blend shapes hold it in, a `uint64`, 0 for a mesh with neither. Then each simpler mesh, four
        `float64`: the first corner of the mesh it stands for, where its own corners are in
        `vertex_of_each_corner` and how many, and how far off it lies, as a share of half the
        diagonal of its box; those of one mesh after each other, the finest first."""
    @property
    def see_through(self) -> list[tuple[int, int, tuple[float, float, float]]]:
        """Each see-through mesh's corners and where it stands, in the order they are laid out:
        `(first_corner, corner_count, (x, y, z))`, so a draw can lay them farthest first."""
    @property
    def materialx_materials(self) -> "list[dict[str, Any]]":
        """Each material drawn through a MaterialX document, as `{"index", "path", "document",
        "material", "images", "given", "opaque", "see_through", "copied"}`: `material` the document's
        material by name, or `None` for its first; `images` each `(image file as the document names
        it, image index)`; `given` the values the stage gives its document's inputs, as
        `SceneStage.given_materialx_values_of` lists them; and its corners as
        `preview_surface_materials` holds them."""
    @property
    def preview_surface_materials(self) -> "list[dict[str, Any]]":
        """Each Preview Surface and glTF file's material drawn, as `{"index", "path", "model",
        "inputs", "opacity", "opacity_mode", "glass", "opaque", "see_through", "copied"}`, the meshes
        bound to no material as one at index -1: `model` the MaterialX node it draws through,
        `UsdPreviewSurface` or `gltf_pbr`; each input under that node's name for it as its value's
        numbers or its texture read, `{"image", "channel", "scale", "bias", "srgb", "wrap",
        "second_set", "placement"}`, `placement` `None` or how its coordinates are moved, `(across,
        up, moved)`, a pair each;
        `opacity` its number, or `None` where a texture feeds it; `glass` whether what is behind it
        shows bent through it; `opaque` each opaque mesh's `(first corner, corner count)`,
        `see_through` each see-through mesh's `(first corner, corner count, (x, y, z))`, and
        `copied` each mesh of an instanced object, drawn once for each of its copies, as `(object,
        first corner, corner count, whether it is see-through)`."""
    @property
    def records(self) -> bytes:
        """The records texture's texels, four little-endian floats each, row by row."""
    @property
    def record_rows(self) -> int: ...
    @property
    def deformations(self) -> bytes:
        """The deformations texture's texels, four little-endian floats each, row by row: every
        blend shape's offset of each point and of its normal, then every skinned point's joints and
        their weights, then each corner's second texture coordinates, two corners a texel."""
    @property
    def deformation_rows(self) -> int: ...
    @property
    def deformations_generation(self) -> int:
        """A number no other deformations texture has, the same as the drawing before's when this
        drawing kept its blend shapes and skins, so a reader that uploaded that one need not upload
        it again."""
    @property
    def first_material_texel(self) -> int: ...
    @property
    def first_light_texel(self) -> int: ...
    @property
    def lights(self) -> "list[tuple[str, str]]":
        """The path and kind of each light the records texture holds, by its index: `distant`,
        `sphere`, `spot`, `rect`, `disk` or `dome`."""
    @property
    def hidden_lights(self) -> "list[str]":
        """The path of each of `lights` an edit hid since the drawing was laid out, which lights nothing."""
    @property
    def stage_number(self) -> int:
        """A number no other opened stage has, the same for every drawing of one stage: an
        image uploaded for a drawing of this stage holds what the same path does in another of
        its drawings, and not in a drawing of another stage, which decodes its files afresh."""
    @property
    def image_paths(self) -> "list[str]":
        """The path of every image a material or a light reads, by the index its records
        name."""
    @property
    def images_read(self) -> "tuple[list[list[int]], list[int]]":
        """The indices of the images each material's record names, by the material's index, then
        those the lights' records name."""
    @property
    def images_of_the_shapes(self) -> "list[int]":
        """The indices of the images saying what shape the surfaces are, their opacity and their
        heights: all that a draw of their shadows reads."""
    def image(self, index: int) -> "tuple[int, int, str]":
        """Image `index` of `image_paths` as `(width, height, format)`, its format
        `rgba8_unorm` or `rgba16_float`. Raises `IndexError` for an index past the images."""
    def image_texels(self, index: int) -> bytes:
        """Image `index`'s texels, row by row from the top, in the format `image` names, a
        float's little-endian. Raises `IndexError` for an index past the images."""
    @property
    def vertex_of_each_corner(self) -> bytes:
        """The vertex each corner is drawn as, a `uint32` each by the corner's index: the first
        corner that holds all a draw reads of it. After them those of the simpler meshes."""
    @property
    def vertices_generation(self) -> int:
        """A number no other vertices have, the same as the drawing before's when this drawing
        kept its vertices, so a reader that uploaded those need not upload them again."""
    @property
    def environment(self) -> "tuple[str, int, int, str, list[float]] | None":
        """The latitude-longitude image a dome light lights the scene from, or `None` for a
        stage with none: `(path, width, height, format, into_the_image)`, its format
        `rgba8_unorm`, sRGB-encoded, or `rgba16_float`, and `into_the_image` the nine numbers,
        row by row, of the matrix taking a direction in the stage's space into the image's
        frame, OpenEXR's: +Y its top row, +Z the middle of its image and +X a quarter of the way
        across."""
    @property
    def environment_radiance(self) -> "tuple[float, float, float] | None":
        """The light the environment's dome sends where its image is white, its color times
        its intensity, as red, green and blue; `None` for a stage with no environment."""
    def environment_texels(self) -> bytes:
        """The environment's texels, row by row from the top, in the format `environment`
        names, a float's little-endian; empty for a stage with none."""
    @property
    def z_up(self) -> bool:
        """Whether the stage's up axis is Z rather than Y."""
    @property
    def unreadable_textures(self) -> list[tuple[str, str]]:
        """Every texture a material reads that could not be read or decoded, as
        `(path, reason)`."""
    @property
    def left_out_of_instances(self) -> tuple[int, int]:
        """The meshes inside the stage's instances that are not drawn, as the scene has more than
        `MOST_TRIANGLES`, as `(meshes, triangles)`."""
    @property
    def bounds(
        self,
    ) -> tuple[tuple[float, float, float], tuple[float, float, float]] | None:
        """The box the stage's meshes fill, as `(lowest, highest)`, or `None` for a stage with
        nothing to draw."""
    def view(
        self,
        width: int,
        height: int,
        framed: tuple[tuple[float, float, float], tuple[float, float, float]] | None = None,
        camera_world: Sequence[float] | None = None,
        camera: str | None = None,
        copies: tuple[tuple[float, float, float], tuple[float, float, float]] | None = None,
    ) -> tuple[
        list[float], tuple[float, float, float], tuple[float, float, float], float, float, bool
    ]:
        """What a picture `width` by `height` pixels looks through, as `(clip_columns, eye,
        forward, near, far, orthographic)`: the sixteen numbers of the four columns that take a
        point to Vulkan's clip space, where the camera is, which way it looks, the depths it
        draws between and whether it is orthographic. A stage without a camera is framed around
        `framed`, a `bounds` of an earlier drawing, or around its own bounds without one.

        `camera` is the path of the camera to look through, the stage's first for `None` and for
        one the stage does not have. `camera_world`, a Transform's sixteen numbers row by row,
        places it there with the same lens, as it stands at another time code; a stage without a
        camera ignores it. `copies`, the box the copies of its instanced objects fill together,
        is drawn whole too, as `bounds` leaves them out."""
    def cameras(self, width: int, height: int) -> list[tuple[str, float, float, bool, float, float]]:
        """Every camera of the stage, in prim order, as `(path, half_width, half_height,
        orthographic, opening, focus_distance)`: half of what a picture `width` by `height` pixels shows through it, at a
        distance of one from a perspective camera and at any from an orthographic one, how wide its
        lens's opening is, 0 for one that focuses everything, and how far away what is in focus is,
        both in scene units."""
    def editor_view(
        self,
        width: int,
        height: int,
        camera: Sequence[float],
        field_of_view: float,
        copies: tuple[tuple[float, float, float], tuple[float, float, float]] | None = None,
    ) -> tuple[
        tuple[
            list[float], tuple[float, float, float], tuple[float, float, float], float, float, bool
        ],
        list[float],
        list[float],
    ]:
        """What an editor view `width` by `height` pixels looks through: the view camera whose
        world transform is `camera`, a Transform's sixteen numbers row by row, and whose vertical
        field of view is `field_of_view` degrees. Handed back as `(view, view_matrix,
        projection_matrix)`: `view` as `view` hands it back, and the two matrices as sixteen
        numbers row by row, each multiplying a column, that take a point from the stage's space
        to the camera's and from there to Vulkan's clip space. `copies` as `view` takes it."""
    def path_of_mesh(self, index: int) -> str | None:
        """The path of the mesh whose corners name `index`, as the pick pass draws `index + 1`;
        `None` for an index no mesh has."""


def compressed_images(
    textures: DrawingTextures, indices: "list[int]", kept_in: str | PathLike[str]
) -> "list[tuple[int, int, bytes] | None]":
    """Each image of `textures` that `indices` name, compressed for a graphics card that samples
    BC7: `(blocks_across, rows_of_blocks, blocks)`, 16 bytes a block, every mip level's after the
    level before's; `None` for an image better uploaded as its texels. Compressed over every core
    of the machine and kept in the folder `kept_in`, which an image compressed before is read from.
    Raises `IndexError` for an index past the images."""


def boxes_laid_out(textures: DrawingTextures) -> bytes:
    """The box each mesh `textures` lays out fills in its own space, in order, as its pose holds it: 24
    bytes each, the lowest and then the highest corner, three `float32`s each."""


def meshes_laid_out(
    textures: DrawingTextures, named_before: "DrawingTextures | None" = None
) -> "tuple[list[int], list[str]] | None":
    """The first corner of each mesh `textures` lays out, in order, and the mesh's prim path: `None`
    where `named_before`, the drawing those were last asked of, holds the same."""

def mesh_spheres(textures: DrawingTextures, most: int) -> bytes:
    """Where each mesh the bounds of `textures` take in stands, at most `most` of them, picked evenly
    from more, as four little-endian `float32`s: the middle of its box in the stage's space, and half
    the box's diagonal."""

def shares_of_the_brightest(lights: bytes, suns: "Sequence[float]", meshes: bytes) -> tuple[list[float], list[float]]:
    """The light each of `lights`, a place and a power of four `float64`s, and then each of `suns`,
    which reach every mesh alike, sends each of `meshes`, a middle and half a size of four `float64`s,
    as a share of what the brightest there sends it: its mean over the meshes, and its most. A light
    sends its power over its distance squared, no nearer than half a mesh's own size."""

def meshes_tiles_see(tiles: bytes, least_across: "Sequence[float]", boxes: bytes, shown: bytes, wider: float) -> bytes:
    """Whether the view of each of `tiles`, its texels' `float32`s, sees each mesh, and whether it
    would were it `wider`, a share of how far ahead of the light the mesh is: a byte a mesh, tile by
    tile, 1 for the one and 2 for the other added up. `boxes` holds the middle of each mesh's box and
    half its widths, `float64`s, and `shown` where it is shown, as `meshes_shown` tells both. A mesh
    that reaches across less than `least_across` of how far ahead it is, each tile's own, is not seen."""

def steps_simpler_in_tiles(
    tiles: bytes, most_off: "Sequence[float]", boxes: bytes, shown: bytes, simpler_of: bytes, off: bytes, once_drawn: float
) -> bytes:
    """How many steps simpler each of `tiles`, its texels' `float32`s, may draw each mesh, a byte a mesh,
    tile by tile: as many as leave it at most `most_off` off, a share of half the tile, each tile's own, and
    sixteen times as many as leave it at most `once_drawn` times as far off, neither above fifteen.
    `boxes` and `shown` are as `meshes_tiles_see` takes them, and one not shown in its box is drawn as it
    is. `simpler_of` holds the first of each mesh's simpler ones and how many, `uint32`s, and `off` how far
    off it each of them lies, a share of half the diagonal of its box, the finest first, `float64`s."""

def sounds_of(stage: SceneStage) -> "list[dict[str, Any]]":
    """Each sound of `stage`, its `SpatialAudio` prims that name a file, in prim order: its `path`,
    `file`, whether it is `spatial`, `loops`, is played `from_the_stage_start` and
    `stops_at_the_end_time`, its `start`, `end` and `media_offset` in seconds, its `gain`, whether
    the `gain_changes` over time, and `full_volume_within`, in meters or `None`. Those under an
    invisible or inactive prim, and those inside an instance, are left out."""

def gain_of_the_sound_at(stage: SceneStage, path: str, time_code: float) -> float:
    """How loud the sound at `path` of `stage` is played at `time_code`."""

def first_visible_camera(stage: SceneStage) -> "str | None":
    """The path of the first visible camera of `stage`, or `None` for a stage without one."""

def time_and_length_units(stage: SceneStage) -> tuple[float, float]:
    """How many time codes a second of the time line of `stage` holds, and how many meters one of
    its units is."""

def sound_samples(path: str) -> tuple[int, int, bytes]:
    """The MP3 or WAV file at `path` as `(samples a second, channels, samples)`: the samples are
    little-endian 32-bit floats, one of each channel after another. Raises `ValueError` for a file
    that does not decode."""

def mixed_sounds(
    bands: Sequence[Buffer],
    channels: Buffer,
    samples: Buffer,
    loudness: Buffer,
    echoed: Buffer,
    count: int,
) -> bytes:
    """The next `count` samples of some sounds as `float32`s: all of the left ear's, then the
    right's, then what goes to the echo. `bands` are three arrays of `int16`s that hold every file's
    channels end to end, each followed by its first sample again, the two lower bands at half the
    rate.

    The other arrays have two rows a sound, its left ear's and then its right's. `channels` holds
    `int64`s: where the file's channel begins in the lower bands and in the highest, how many samples
    long it is there, whether it loops, and whether it starts mid-file. `samples` holds `float64`s:
    the sample of the file it is read from and the one it is read towards, and those it sounds from
    and until. `loudness` holds `float32`s: how loud each band is at the block's start, then at its
    end; `echoed`, with one row a sound, the same of what the left ear hears for the echo. Raises
    `ValueError` for a channel past what `bands` hold."""

def gltf_animation_length(path: str) -> "float | None":
    """How long the first animation of the glTF or GLB file at `path` is, in seconds, or `None`
    for a file with none. Raises `ValueError` for a file that does not read."""

def default_prim_of(path: str) -> "str | None":
    """The default prim the USD file at `path` names, which a Model adds of it, or `None` where
    it names none. Raises `ValueError` for a file that does not read."""
